import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import static java.lang.Math.abs;

/** Follow the actual objects returned by SpawnBulletI through the group
 * update, the next pooling pass and allocations by two different callers. */
public final class CheckBulletReferences {
    private static final LAccess[] fields = {
        LAccess.x, LAccess.y, LAccess.dead, LAccess.health, LAccess.rotation,
        LAccess.velocityX, LAccess.velocityY, LAccess.team, LAccess.shootX, LAccess.shootY,
        LAccess.bulletTime, LAccess.bulletLifetime
    };
    private final DataInputStream in;
    private final Map<String, Integer> errors = new TreeMap<>();
    private int frame, trial, aliases, rotating, sensors;
    private boolean moving;
    private int missingType;

    private CheckBulletReferences(DataInputStream in){
        this.in = in;
    }

    private void check(String field, float rust, float jar){
        if(abs(rust - jar) <= 0.0005f) return;
        if(errors.merge(field, 1, Integer::sum) == 1)
            System.err.println("trial=" + trial + " frame=" + frame + " " + field +
                " Rust=" + rust + " JAR=" + jar);
    }

    private static LVar n(float value){
        return CheckLogicControl.num(value);
    }

    private static LVar obj(Object value){
        return CheckLogicControl.obj(value);
    }

    private Bullet spawn(LExecutor exec, int i, int duration){
        LVar out = obj(null);
        var team = i % 2 == 0 ? Team.crux : Team.sharded;
        new LExecutor.SpawnBulletI(out, obj(Vars.content.unit(0)), n(0), n(13 + i), n(15 + i),
            n(moving ? 45*i : 0), obj(team), obj(null), n(12 + i), n(moving ? 0.75f : 0f), n(1), n(2), n(3)).run(exec);
        Bullet b = (Bullet)out.obj();
        b.setProp(LAccess.bulletLifetime, duration);
        return b;
    }

    private void sample(Bullet[] refs, String phase) throws IOException {
        for(var b : refs) for(var sensor : fields){
            check(phase + " " + sensor, in.readFloat(), (float)b.sense(sensor));
            sensors++;
        }
    }

    private void run() throws IOException {
        Time.clear();
        Time.delta = 1f;
        Groups.bullet.clear();
        Groups.updatePooling();
        var exec = CheckLogicOrders.executor(0);
        var shooter = (Unit)exec.unit.obj();
        shooter.rotation = 0f;
        shooter.updateLastPosition();
        for(var m : shooter.mounts) m.reload = 60f;
        moving = in.readBoolean();
        int watched = in.readUnsignedByte();
        var refs = new Bullet[4];
        for(int i = 0; i < refs.length; i++) refs[i] = spawn(exec, i, in.readUnsignedByte());
        new LExecutor.UnitControlI(LUnitControl.targetp, obj(refs[watched]), n(1), n(0), n(0), n(0)).run(exec);
        for(frame = 0; frame <= 10; frame++){
            if(frame > 0) Groups.bullet.update();
            sample(refs, "after update");
            Groups.updatePooling();
            if(frame == 4){
                var old = refs[watched];
                if(old.type != null || old.isAdded()) throw new AssertionError("expected free slot");
                for(var access : new LAccess[]{LAccess.maxHealth, LAccess.range, LAccess.speed, LAccess.size}){
                    var query = new LExecutor.SenseI(obj(old), n(0), obj(access));
                    try{
                        query.run(exec);
                        throw new AssertionError("expected a missing bullet type for " + access);
                    }catch(NullPointerException missing){
                        missingType++;
                    }
                }
            }
            if(frame == 5){
                Vars.content.unit(0).weapons.first().bullet.create(null, Team.crux,
                    136f, 152f, 0f, 16f, moving ? 0.75f : 0f, 1f, null, null, 16f, 24f);
            }
            if(frame >= 6 && frame <= 9){
                var next = spawn(exec, frame - 1, 60);
                int slot = -1;
                for(int j = 0; j < refs.length; j++) if(refs[j] == next) slot = j;
                check("identity", in.readByte(), slot);
                if(slot != -1){
                    aliases++;
                    refs[slot].setProp(LAccess.health, 70f + slot);
                }
            }
            sample(refs, "before unit");
            Groups.bullet.updatePhysics();
            var ai = (LogicAI)shooter.controller();
            ai.updateWeapons();
            ai.updateMovement();
            for(var sensor : new LAccess[]{LAccess.shooting, LAccess.shootX, LAccess.shootY})
                check("shooter " + sensor, in.readFloat(), (float)shooter.sense(sensor));
            var mount = shooter.mounts[0];
            check("aimX", in.readFloat(), mount.aimX);
            check("aimY", in.readFloat(), mount.aimY);
            check("rotate", in.readBoolean() ? 1 : 0, mount.rotate ? 1 : 0);
            if(mount.rotate) rotating++;
        }
        shooter.remove();
    }

    private void spill(int fillers, boolean earlier) throws IOException {
        Time.clear();
        Time.delta = 1f;
        Groups.bullet.clear();
        Groups.updatePooling();
        var exec = CheckLogicOrders.executor(0);
        Bullet[] refs = new Bullet[4];
        for (int i = 0; i < refs.length; i++) refs[i] = spawn(exec, i, 1);
        // Begin with an empty free list even after another scenario.
        var pool = arc.util.pooling.Pools.get(Bullet.class, Bullet::create);
        pool.clear();
        for (int i = 0; i < fillers; i++) Groups.queueFree(Bullet.create());
        if (earlier) Groups.updatePooling();
        Groups.bullet.update();
        if (Groups.bullet.size() != 0) throw new AssertionError("unexpired round");
        frame = fillers;
        sample(refs, "removed " + earlier);
        Groups.updatePooling();
        if (pool.getFree() != 5000) throw new AssertionError("pool size " + pool.getFree());
        sample(refs, "reset " + earlier);
        for (int i = 0; i < refs.length; i++) refs[i].setProp(LAccess.health, 101f + i);
        Groups.updatePooling();
        sample(refs, "edited " + earlier);
        for (int i = 0; i < 4; i++) {
            var next = spawn(exec, i + 4, 120);
            int slot = -1;
            for (int j = 0; j < refs.length; j++) if (refs[j] == next) slot = j;
            check("object", in.readByte(), slot);
            if (slot >= 0) aliases++;
        }
        sample(refs, "new flights " + earlier);
        trial++;
    }

    static void limits(Path dir) throws IOException {
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("logic-spill.bin"))))) {
            var t = new CheckBulletReferences(in);
            for (int fillers = 4996; fillers <= 5001; fillers++) {
                for (boolean earlier : new boolean[]{false, true}) {
                    for (boolean moving : new boolean[]{false, true}) {
                        t.moving = moving;
                        t.spill(fillers, earlier);
                    }
                }
            }
            String summary = "bullet overflow trials=" + t.trial + " aliases=" + t.aliases + " sensors=" + t.sensors;
            if (in.available() != 0 || t.trial != 24 || t.aliases != 40 || t.sensors != 4608 || !t.errors.isEmpty())
                throw new AssertionError(summary + " " + t.errors);
            System.out.println("OK " + summary);
        }
    }

    static void compare(Path dir) throws IOException {
        Vars.collisions = new mindustry.entities.EntityCollisions();
        arc.Core.audio = new arc.mock.MockAudio();
        arc.Core.camera = new arc.graphics.Camera();
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("logic-reuse.bin"))))){
            var t = new CheckBulletReferences(in);
            while(in.available() > 0){
                t.run();
                t.trial++;
            }
            if(t.trial != 96 || t.aliases != 288 || t.rotating != 1056 || t.sensors != 101376 ||
                t.missingType != 384 || !t.errors.isEmpty())
                throw new AssertionError("bullet references trials=" + t.trial + " aliases=" +
                    t.aliases + " rotate=" + t.rotating + " differences=" + t.errors);
            System.out.println("OK bullet references trials=" + t.trial + " aliases=" + t.aliases +
                " rotating=" + t.rotating + " sensors=" + t.sensors + " missingType=" + t.missingType);
        }
    }

    public static void main(String[] args) throws IOException {
        CheckLogicOrders.init();
        compare(Path.of(args[0]));
        limits(Path.of(args[0]));
    }
}
