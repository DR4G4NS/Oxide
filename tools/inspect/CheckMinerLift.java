import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.UnitCommand;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;

/** Observe miner movement and weapons on turns that do not complete
 * the usual trip to the ore or back to the core. */
public final class CheckMinerLift {
    private final DataInputStream in;
    private final Map<String,Integer> diff = new TreeMap<>();
    private int kind, mode, step, turns, airborne, mining, shooting, shots;
    private float height;

    private CheckMinerLift(DataInputStream in){
        this.in = in;
    }

    private void check(String key, float rust, float jar){
        if(Math.abs(rust - jar) <= 0.0005f) return;
        if(diff.merge(kind + "/" + mode + "/" + key, 1, Integer::sum) == 1)
            System.err.println(kind + "/" + mode + " h=" + height + " step=" + step +
                " " + key + " Rust=" + rust + " JAR=" + jar);
    }

    private void sample() throws Exception {
        kind = in.readShort();
        mode = in.readUnsignedByte();
        Groups.init();
        Time.clear();
        var core = CheckMinerFlight.arena(40, mode == 6 || mode == 8 ? -1 : (29 << 16) | 24);
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        Vars.state.rules.waves = true;
        Vars.state.rules.coreIncinerates = mode == 11;
        if(mode == 1) Vars.state.teams.unregisterCore(core);
        var lead = Vars.content.item(1);
        Time.time = 1000f;
        Time.setInternalTime(1000);
        var u = Vars.content.unit(kind).create(Team.sharded);
        var foe = Vars.content.unit(0).create(Team.crux);
        u.id = in.readInt();
        foe.id = in.readInt();
        u.elevation = height = in.readFloat();
        u.set(192f,192f);
        foe.set(236f,192f);
        u.rotation = 0;
        u.add();
        foe.add();
        u.updateLastPosition();
        foe.updateLastPosition();
        u.command().command(UnitCommand.mineCommand);
        for(step = 0; step < 96; step++){
            Time.delta = in.readFloat();
            int stock = in.readInt(), held = in.readInt();
            if(stock >= 0){
                if(stock > 0 && stock != core.storageCapacity)
                    throw new AssertionError("capacity " + stock + "/" + core.storageCapacity);
                core.items.set(lead, stock);
            }
            if(held >= 0) u.stack.set(mode == 9 || mode == 10 ? Vars.content.item(0) : lead, held);
            Vars.state.rules.unitMineSpeedMultiplier = in.readBoolean() ? 1f : 0f;
            Time.update();
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            if(step == 0) arc.math.Mathf.rand.setSeed(711 + kind);
            u.update();
            check("shooting", in.readBoolean() ? 1 : 0, u.isShooting ? 1 : 0);
            check("mine", in.readInt(), u.mineTile == null ? -1 : u.mineTile.pos());
            check("stack", in.readInt(), u.stack.amount);
            check("stock", in.readInt(), core.items.get(lead));
            check("copper", in.readInt(), core.items.get(Vars.content.item(0)));
            check("height", in.readFloat(), u.elevation);
            check("x", in.readFloat(), u.x);
            check("y", in.readFloat(), u.y);
            check("vx", in.readFloat(), u.vel.x);
            check("vy", in.readFloat(), u.vel.y);
            check("rotation", in.readFloat(), u.rotation);
            check("progress", in.readFloat(), u.mineTimer);
            if(u.isFlying()) airborne++;
            if(u.mineTile != null) mining++;
            if(u.isShooting) shooting++;
            for(var m : u.mounts){
                check("warmup", in.readFloat(), m.warmup);
                check("reload", in.readFloat(), m.reload);
                check("shots", in.readInt(), m.totalShots);
                if(step == 95) shots += m.totalShots;
            }
            turns++;
        }
    }

    static void compare(Path dir) throws Exception {
        var file = dir.resolve("miner-lift-" + Version.buildString() + ".bin");
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
            var t = new CheckMinerLift(in);
            while(in.available() > 0) t.sample();
            String counts = " turns=" + t.turns + " airborne=" + t.airborne +
                " mining=" + t.mining + " shooting=" + t.shooting + " shots=" + t.shots;
            if(t.turns != 10368 || t.airborne != 9179 || t.mining != 5625 ||
                t.shooting != 7716 || t.shots != 184 || !t.diff.isEmpty())
                throw new AssertionError("miner lift" + counts + " differences=" + t.diff);
            System.out.println("OK miner lift" + counts);
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        compare(Path.of(args[0]));
    }
}
