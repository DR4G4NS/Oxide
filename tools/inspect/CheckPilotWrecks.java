import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;

/** Observe the former aircraft after Player.clearUnit, through impact. */
final class CheckPilotWrecks {
    final CheckFallingEffects trace = new CheckFallingEffects();
    int cases, samples, firing, mounts, rounds, healed, other, beams, stacks, deliveries;

    void scenario(DataInputStream in) throws Exception {
        CheckFieldTurns.ocean();
        Vars.state.rules.waves = false;
        Vars.state.rules.unitCrashDamageMultiplier = 0f;
        Vars.state.rules.damageExplosions = false;
        Time.clear();
        Time.time = 400;
        Time.setInternalTime(400);
        var tile = Vars.world.tile(15, 26);
        tile.setBlock(Vars.content.block(216), Team.sharded, 0);
        var wall = tile.build;
        wall.health = 40f;
        Time.delta = 1;
        int kind = in.readShort(), mode = in.readUnsignedByte(), id = in.readInt();
        Unit u = Vars.content.unit(kind).create(Team.sharded);
        u.id = id;
        u.spawnedByCore = mode < 5;
        u.set(120, 160);
        u.rotation = 90;
        u.health = 100;
        Player p = Player.create();
        p.id = 71;
        p.team(Team.sharded);
        p.con = new CheckPlayerMotion.Local();
        p.con.player = p;
        p.add();
        if(mode < 5){
            // CoreBlock installs the player directly before adding the
            // unit. Possession instead saves the prior CommandAI order.
            if(mode == 2) p.lastCommand = mindustry.ai.UnitCommand.moveCommand;
            u.controller(p);
            u.add();
        }else{
            u.add();
            p.unit(u);
        }
        u.snapSync();
        u.updateLastPosition();
        u.aim(120,264);
        boolean held = mode != 0 && mode != 5;
        u.controlWeapons(held, held);
        arc.math.Mathf.rand.setSeed(8761 + kind);
        if(mode == 3) for(var m : u.mounts) m.weapon.update(u, m);
        if(u.type.mineTier >= 0){
            var ore = new mindustry.world.Tile(12,20,33,u.type.mineWalls?177:167,u.type.mineWalls?92:0);
            Vars.world.tiles.set(12,20,ore);
            var item = u.getMineResult(ore);
            if(item == null) throw new AssertionError("ore " + kind);
            if(mode == 0 || mode == 2 || mode == 5 || mode == 7){
                u.mineTile = ore;
                u.mineTimer = 33.5f;
            }
            if(mode == 2 || mode == 4 || mode == 6 || mode == 7){
                mindustry.input.InputHandler.transferItemToUnit(item,96,160,u);
                deliveries++;
            }
        }
        trace.net.uid = id;
        trace.net.sequence = 0;
        if(mode < 5) u.damagePierce(100f);
        else u.kill();
        if(!u.dead || !p.dead() || !u.isAdded()) throw new AssertionError("death " + kind);
        p.update();
        arc.math.Mathf.rand.setSeed(7812 + kind);
        var ids = mindustry.entities.EntityGroup.class.getDeclaredField("lastId");
        ids.setAccessible(true);
        ids.setInt(null, in.readInt());
        for(int t=0; t<72; t++){
            trace.where = kind + "/" + mode + " tick=" + t;
            if((mode == 2 || mode == 7) && t == 8 || mode == 4 && t == 0) p.remove();
            if(t > 0){
                Vars.state.updateId++;
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                Time.update();
                u.update();
                if(p.isAdded()) p.update();
            }
            int total = in.readInt();
            trace.check("lifecycle", u.isAdded() ? 1 : 12, trace.net.sequence);
            boolean present = in.readBoolean();
            if(u.isAdded() != present || Groups.unit.size() != total)
                throw new AssertionError(trace.where + " roster expected " + total + " actual " + Groups.unit.size());
            if(!present){
                trace.check("impact", in.readInt(), Groups.bullet.size());
                other += total;
                rounds += Groups.bullet.size();
                if(wall.health > 40f) healed++;
                cases++;
                return;
            }
            trace.check("player", in.readBoolean()?1:0, u.isPlayer()?1:0);
            trace.check("shoot", in.readBoolean()?1:0, u.isShooting?1:0);
            trace.check("x", in.readFloat(), u.x);
            trace.check("y", in.readFloat(), u.y);
            trace.check("angle", in.readFloat(), u.rotation);
            trace.check("elevation", in.readFloat(), u.elevation);
            trace.check("aimX", in.readFloat(), u.aimX);
            trace.check("aimY", in.readFloat(), u.aimY);
            if(in.readUnsignedByte()!=u.mounts.length) throw new AssertionError(trace.where + " mounts");
            for(var m : u.mounts){
                trace.check("trigger", in.readBoolean()?1:0, m.shoot?1:0);
                trace.check("rotate", in.readBoolean()?1:0, m.rotate?1:0);
                trace.check("wx", in.readFloat(), m.aimX);
                trace.check("wy", in.readFloat(), m.aimY);
                trace.check("rotation", in.readFloat(), m.rotation);
                trace.check("reload", in.readFloat(), m.reload);
                trace.check("warmup", in.readFloat(), m.warmup);
                trace.check("total", in.readInt(), m.totalShots);
                mounts++;
            }
            CheckFallingGuns.launches(in, trace::check);
            trace.check("wall", in.readFloat(), wall.health);
            trace.check("mine", in.readInt(), u.mineTile == null ? -1 : u.mineTile.pos());
            trace.check("mineTimer", in.readFloat(), u.mineTimer);
            trace.check("item", in.readShort(), u.stack.item.id);
            trace.check("amount", in.readInt(), u.stack.amount);
            if(u.mineTile != null) beams++;
            if(u.stack.amount > 0) stacks++;
            CheckFallingSave.context = trace.where;
            var random = arc.math.Mathf.rand;
            long a = random.seed0, b = random.seed1;
            int cursor = ids.getInt(null);
            CheckFallingSave.sync(in, true, true);
            ids.setInt(null, cursor);
            random.setState(a,b);
            samples++;
            if(u.isShooting) firing++;
        }
        throw new AssertionError("ship did not land");
    }

    void run(Path dir) throws Exception {
        var net = Vars.net;
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("pilot-guns.bin"))))){
            Vars.net = trace.net;
            while(in.available() > 0) scenario(in);
        }finally{
            Vars.net = net;
        }
        String label = "pilot wrecks cases=" + cases + " samples=" + samples +
            " firing=" + firing + " mounts=" + mounts + " rounds=" + rounds + " healed=" + healed + " other=" + other + " syncs=" + CheckFallingSave.replicated +
            " beams=" + beams + " stacks=" + stacks + " deliveries=" + deliveries;
        if(cases != 90 || samples != 5040 || firing != 3584 || mounts != 10416 ||
            rounds != 194 || healed != 18 || other != 6 || CheckFallingSave.replicated != 5172 ||
            beams != 840 || stacks != 1674 || deliveries != 30 ||
            CheckFallingSave.mounts != mounts || !trace.errors.isEmpty())
            throw new AssertionError(label + " " + trace.errors);
        System.out.println("OK " + label);
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Vars.netServer = new mindustry.core.NetServer();
        new CheckPilotWrecks().run(Path.of(args[0]));
    }
}
