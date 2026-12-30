import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Groups;

/** Run the entire server unit update after interleaving movement and
 * firing orders. The world contains only the controlled body and host. */
public final class CheckControllerTurns {
    private final DataInputStream in;
    private final Map<String,Integer> diff = new TreeMap<>();
    private int kind, mode, step, turns, shooting, airborne, shots;
    private String where;

    private CheckControllerTurns(DataInputStream in){
        this.in = in;
    }

    private void check(String key, float rust, float jar){
        if(Math.abs(rust - jar) <= 0.0005f) return;
        if(diff.merge(kind + "/" + key, 1, Integer::sum) == 1)
            System.err.println(where + " " + key + " Rust=" + rust + " JAR=" + jar);
    }

    private void flag(String key, boolean value) throws Exception {
        check(key, in.readBoolean() ? 1 : 0, value ? 1 : 0);
    }

    private void sample() throws Exception {
        CheckMounts.reset();
        Time.time = 0f;
        Time.setInternalTime(0);
        kind = in.readShort();
        mode = in.readUnsignedByte();
        var u = Vars.content.unit(kind).create(Team.sharded);
        u.id = 1340 + kind;
        u.set(96,128);
        u.rotation = 0f;
        if(mode == 5) u.vel.set(0.75f, -0.35f);
        u.add();
        u.updateLastPosition();
        var exec = CheckLogicControl.executor(u);
        exec.thisv = CheckLogicControl.obj(Vars.world.build(2,2));
        for(step = 0; step < 128; step++){
            where = kind + " mode=" + mode + " step=" + step;
            Time.delta = in.readFloat();
            for(int n = in.readUnsignedByte(); n > 0; n--)
                CheckLogicOrders.issue(exec, in.readUTF());
            Time.update();
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            u.update();
            if(!(u.controller() instanceof LogicAI))
                throw new AssertionError(where + " controller=" + u.controller());
            check("x", in.readFloat(), u.x);
            check("y", in.readFloat(), u.y);
            check("vx", in.readFloat(), u.vel.x);
            check("vy", in.readFloat(), u.vel.y);
            check("rotation", in.readFloat(), u.rotation);
            check("elevation", in.readFloat(), u.elevation);
            check("aimX", in.readFloat(), u.aimX);
            check("aimY", in.readFloat(), u.aimY);
            flag("shooting", u.isShooting);
            if(u.isShooting) shooting++;
            if(u.type.canBoost && u.isFlying()) airborne++;
            int guns = in.readUnsignedByte();
            if(guns != u.mounts.length)
                throw new AssertionError(where + " mounts=" + guns + "/" + u.mounts.length);
            int k = 0;
            for(var m : u.mounts){
                String name = "m" + k++ + ".";
                flag(name + "rotate", m.rotate);
                flag(name + "shoot", m.shoot);
                check(name + "aimX", in.readFloat(), m.aimX);
                check(name + "aimY", in.readFloat(), m.aimY);
                check(name + "rotation", in.readFloat(), m.rotation);
                check(name + "warmup", in.readFloat(), m.warmup);
                check(name + "reload", in.readFloat(), m.reload);
                check(name + "shots", in.readInt(), m.totalShots);
                if(step == 127) shots += m.totalShots;
            }
            turns++;
        }
    }

    static void compare(Path dir) throws Exception {
        Vars.collisions = new mindustry.entities.EntityCollisions();
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        Vars.spawner = new mindustry.ai.WaveSpawner();
        Vars.controlPath = new mindustry.ai.ControlPathfinder();
        arc.Core.audio = new arc.mock.MockAudio();
        arc.Core.camera = new arc.graphics.Camera();
        arc.Core.graphics = new arc.mock.MockGraphics();
        Groups.resize(-250,-250,800,800);
        var input = dir.resolve("logic-pilots-" + Version.buildString() + ".bin");
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(input)))){
            var t = new CheckControllerTurns(in);
            while(in.available() > 0) t.sample();
            String counts = " turns=" + t.turns + " shooting=" + t.shooting +
                " airborne=" + t.airborne + " shots=" + t.shots;
            if(t.turns != 8192 || t.shooting != 3633 || t.airborne != 1206 ||
                t.shots != 129 || !t.diff.isEmpty())
                throw new AssertionError("controller" + counts + " differences=" + t.diff);
            System.out.println("OK controller" + counts);
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicOrders.init();
        compare(Path.of(args[0]));
    }
}
