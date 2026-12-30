import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;

/** Observe the former core body after Player.clearUnit, through impact. */
final class CheckPilotWrecks {
    final CheckFallingEffects trace = new CheckFallingEffects();
    int cases, samples, firing, mounts, rounds, healed;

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
        u.spawnedByCore = true;
        u.set(120, 160);
        u.rotation = 90;
        u.health = 100;
        u.add();
        Player p = Player.create();
        p.id = 71;
        p.team(Team.sharded);
        p.con = new CheckPlayerMotion.Local();
        p.con.player = p;
        p.add();
        p.unit(u);
        u.snapSync();
        u.updateLastPosition();
        u.aim(120,264);
        u.controlWeapons(mode != 0, mode != 0);
        arc.math.Mathf.rand.setSeed(8761 + kind);
        if(mode == 3) for(var m : u.mounts) m.weapon.update(u, m);
        trace.net.uid = id;
        trace.net.sequence = 0;
        u.damagePierce(100f);
        if(!u.dead || !p.dead() || !u.isAdded()) throw new AssertionError("death " + kind);
        p.update();
        arc.math.Mathf.rand.setSeed(7812 + kind);
        for(int t=0; t<72; t++){
            trace.where = kind + "/" + mode + " tick=" + t;
            if(mode == 2 && t == 8 || mode == 4 && t == 0) p.remove();
            if(t > 0){
                Vars.state.updateId++;
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                Time.update();
                u.update();
                if(p.isAdded()) p.update();
            }
            boolean present = in.readBoolean();
            if(u.isAdded() != present || Groups.unit.size() != (present ? 1 : 0))
                throw new AssertionError(trace.where + " roster");
            if(!present){
                trace.check("impact", in.readInt(), Groups.bullet.size());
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
            CheckFallingSave.context = trace.where;
            var random = arc.math.Mathf.rand;
            long a = random.seed0, b = random.seed1;
            CheckFallingSave.sync(in, true);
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
            " firing=" + firing + " mounts=" + mounts + " rounds=" + rounds + " healed=" + healed;
        if(cases != 30 || samples != 1680 || firing != 1344 || mounts != 3360 ||
            rounds != 72 || healed != 12 || CheckFallingSave.replicated != samples ||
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
