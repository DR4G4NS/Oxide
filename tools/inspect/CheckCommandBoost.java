import arc.Core;
import arc.util.Time;
import java.io.*;
import java.lang.reflect.Field;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Boost near a mobile target with different combinations of patrol,
 * movement, automatic targeting and explicit attack orders. */
public final class CheckCommandBoost {
    private final DataInputStream in;
    private final Map<String,Integer> diff = new TreeMap<>();
    private final Field target;
    private int kind, mode, tick, turns, air, shooting, shots;
    private String route;

    private CheckCommandBoost(DataInputStream in) throws Exception {
        this.in = in;
        target = AIController.class.getDeclaredField("target");
        target.setAccessible(true);
    }

    private void check(String key, float rust, float jar){
        if(Math.abs(rust - jar) <= 0.0005f) return;
        if(diff.merge(route + "/" + key, 1, Integer::sum) == 1)
            System.err.println(route + " step=" + tick + " " + key + " Rust=" + rust + " JAR=" + jar);
    }

    private void flag(String key, boolean value) throws Exception {
        check(key, in.readBoolean() ? 1 : 0, value ? 1 : 0);
    }

    private void sample() throws Exception {
        Groups.clear();
        Vars.state = new GameState();
        Vars.state.rules.unitCap = 1000;
        Vars.indexer = new BlockIndexer();
        Vars.controlPath = new ControlPathfinder();
        Time.clear();
        Time.time = 0f;
        Time.setInternalTime(0);
        kind = in.readShort();
        var u = Vars.content.unit(kind).create(Team.sharded);
        var foe = Vars.content.unit(0).create(Team.crux);
        u.id = in.readInt();
        foe.id = in.readInt();
        mode = in.readUnsignedByte();
        route = kind + "/" + mode;
        u.elevation = in.readBoolean() ? 1f : 0f;
        u.set(248f,425f);
        u.rotation = 0f;
        foe.set(284f,425f);
        u.add();
        foe.add();
        u.updateLastPosition();
        var ai = u.command();
        ai.command(UnitCommand.moveCommand);
        int flags = in.readInt();
        for(var stance : new UnitStance[]{UnitStance.boost, UnitStance.patrol, UnitStance.holdFire})
            if((flags & 1 << stance.id) != 0) ai.setStance(stance);
        int action = in.readUnsignedByte();
        float dest = in.readFloat();
        if(action == 2) ai.commandTarget(foe);
        else if(dest != -1f) ai.commandPosition(new arc.math.geom.Vec2(dest,425f));
        CheckPathfinder.pack();
        Time.time = 1000f;
        Time.setInternalTime(1000);
        for(tick = 0; tick < 144; tick++){
            arc.Events.fire(mindustry.game.EventType.Trigger.update);
            Vars.state.updateId++;
            Time.delta = in.readFloat();
            Time.update();
            foe.set(in.readFloat(),425f);
            if(tick == 0) foe.updateLastPosition();
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            u.update();
            CheckPathfinder.work();
            check("x", in.readFloat(), u.x);
            check("y", in.readFloat(), u.y);
            check("vx", in.readFloat(), u.vel.x);
            check("vy", in.readFloat(), u.vel.y);
            check("rotation", in.readFloat(), u.rotation);
            check("height", in.readFloat(), u.elevation);
            check("aimX", in.readFloat(), u.aimX);
            check("aimY", in.readFloat(), u.aimY);
            flag("shooting", u.isShooting);
            flag("main", target.get(ai) != null);
            if(u.isFlying()) air++;
            if(u.isShooting) shooting++;
            int k = 0;
            for(var m : u.mounts){
                String p = "m" + k++ + ".";
                flag(p + "rotate", m.rotate);
                flag(p + "shoot", m.shoot);
                check(p + "aimX", in.readFloat(), m.aimX);
                check(p + "aimY", in.readFloat(), m.aimY);
                check(p + "rotation", in.readFloat(), m.rotation);
                check(p + "warmup", in.readFloat(), m.warmup);
                check(p + "reload", in.readFloat(), m.reload);
                check(p + "shots", in.readInt(), m.totalShots);
                if(tick == 143) shots += m.totalShots;
            }
            turns++;
        }
    }

    static void compare(Path dir) throws Exception {
        for(int i = 0; i < 112; i++)
            for(int j = 0; j < 112; j++)
                Vars.world.tiles.set(i,j,new Tile(i,j,33,0,0));
        var file = dir.resolve("boost-orders-" + Version.buildString() + ".bin");
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
            var t = new CheckCommandBoost(in);
            while(in.available() > 0) t.sample();
            String counts = " turns=" + t.turns + " airborne=" + t.air +
                " shooting=" + t.shooting + " shots=" + t.shots;
            if(t.turns != 11520 || t.air != 6546 || t.shooting != 7260 ||
                t.shots != 216 || !t.diff.isEmpty())
                throw new AssertionError("command boost" + counts + " differences=" + t.diff);
            System.out.println("OK command boost" + counts);
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckPathfinder.init(112,112);
        Vars.collisions = new mindustry.entities.EntityCollisions();
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        Core.audio = new arc.mock.MockAudio();
        Core.camera = new arc.graphics.Camera();
        Core.graphics = new arc.mock.MockGraphics();
        Groups.resize(-250,-250,1400,1400);
        compare(Path.of(args[0]));
    }
}
