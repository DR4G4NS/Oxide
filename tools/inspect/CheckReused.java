import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;

/** Reuse an actual Bullet instance across artillery, point lasers, flak and continuous beams. */
public final class CheckReused {
    static void check(int round, String name, float expected, float actual) {
        if (Float.floatToIntBits(expected) != Float.floatToIntBits(actual)) {
            throw new AssertionError("round=" + round + " " + name + " Rust=" + expected + " JAR=" + actual);
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Time.time = 240;
        Time.setInternalTime(240);
        int reused = 0, updates = 0, fragments = 0;
        Bullet bullet = null;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0], "reused.bin"))))) {
            for (int n = 0; n < 320; n++) {
                var type = Vars.content.bullet(in.readShort());
                int count = in.readUnsignedByte();
                for (int i = 0; i < count; i++) {
                    Time.delta = in.readFloat();
                    Time.update();
                    Groups.updatePooling();
                    if (i == 0) {
                        var last = bullet;
                        bullet = type.create(null, Team.crux, 128, 128, 0);
                        if (last == bullet) reused++;
                    }
                    Groups.bullet.updatePhysics();
                    Groups.bullet.update();
                    Groups.bullet.collide();
                    if (!bullet.isAdded()) throw new AssertionError("expired in round " + n);
                    check(n, "age", in.readFloat(), bullet.time);
                    for (int s = 0; s < 3; s++) {
                        check(n, type.id + " timer " + s, in.readFloat(), bullet.timer.getTimes()[s]);
                    }
                    updates++;
                }
                bullet.hit = true;
                bullet.remove();
                if (in.readInt() != Groups.bullet.size()) throw new AssertionError("fragments in round " + n);
                for (var child : Groups.bullet) {
                    if (child.type.id != in.readShort()) throw new AssertionError("fragment type");
                    fragments++;
                }
            }
            if (in.read() != -1 || reused != 319) throw new AssertionError("reuses=" + reused);
        }
        System.out.println("OK reused bullets build=" + Version.buildString() + " reused=" + reused + " updates=" + updates + " fragments=" + fragments);
    }
}
