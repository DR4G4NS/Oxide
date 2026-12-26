import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.*;
import mindustry.gen.*;

/** Create each carrier with the official BulletType, keep the original
 * MissileAI and run the entity through its last TimedKill update. */
public final class CheckMissileFlight {
    static int routes, frames, errors;
    static String error;

    static void compare(String field, float rust, float actual) {
        if(!(Math.abs(rust - actual) <= 0.0005f) && error == null)
            error = field + " Oxide=" + rust + " JAR=" + actual;
    }

    static void run(DataInputStream in) throws Exception {
        int bullet = in.readShort(), kind = in.readShort(), id = in.readInt();
        float angle = in.readFloat();
        int scenario = in.readUnsignedByte();
        Vars.state = new GameState();
        Time.clear();
        Time.setInternalTime(240);
        Time.time = 240;
        Unit owner = Vars.content.unit(45).create(Team.crux);
        owner.set(500,500);
        // Assign the same wobble phase before the missile enters the
        // indexed group. UnitDeath resolves the body by the registered ID.
        var next = mindustry.entities.EntityGroup.class.getDeclaredField("lastId");
        next.setAccessible(true);
        next.setInt(null, id);
        Vars.content.bullet(bullet).create(scenario == 0 ? null : owner, Team.crux, 512,512,angle);
        if(Groups.unit.size() != 1) throw new AssertionError("launcher " + bullet);
        Unit m = Groups.unit.index(0);
        if(m.type.id != kind) throw new AssertionError("missile " + kind);
        if(m.id != id) throw new AssertionError("missile id " + m.id + " expected " + id);
        m.updateLastPosition();
        int step = 0;
        boolean reported = false;
        error = null;
        while(true) {
            step++;
            frames++;
            Time.delta = in.readFloat();
            owner.aimX = in.readFloat();
            owner.aimY = in.readFloat();
            if(scenario == 2 && step == 32) owner.dead = true;
            Time.update();
            Groups.unit.updatePhysics();
            m.update();
            boolean present = in.readBoolean();
            if(present != !m.dead)
                throw new AssertionError(kind + " mode=" + scenario + " step=" + step + " dead=" + m.dead);
            if(!present) break;
            compare("x", in.readFloat(), m.x);
            compare("y", in.readFloat(), m.y);
            compare("vx", in.readFloat(), m.vel.x);
            compare("vy", in.readFloat(), m.vel.y);
            compare("angle", in.readFloat(), m.rotation);
            compare("age", in.readFloat(), ((TimedKillc)m).time());
            if(error != null && !reported) {
                errors++;
                reported = true;
                System.err.println(kind + " mode=" + scenario + " step=" + step + " " + error);
            }
        }
        routes++;
        Groups.clear();
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckPathfinder.init(128,128);
        Vars.collisions = new EntityCollisions();
        Vars.fogControl = new FogControl();
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        Vars.spawner = new WaveSpawner();
        Core.audio = new arc.mock.MockAudio();
        Core.camera = new arc.graphics.Camera();
        Core.graphics = new arc.mock.MockGraphics();
        Groups.resize(-250,-250,1600,1600);
        var input = Files.newInputStream(Path.of(args[0], "missiles.bin"));
        try(var in = new DataInputStream(new BufferedInputStream(input))) {
            while(in.available() > 0) run(in);
        }
        if(errors != 0) throw new AssertionError(errors + " missile routes diverged");
        System.out.println("OK missile flights build=" + Version.buildString() + " routes=" + routes + " frames=" + frames);
    }
}
