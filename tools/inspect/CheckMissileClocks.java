import arc.util.Time;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.types.MissileAI;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;

/** Compare per-entity TimedKill values on fractional updates. A native
 * restore reads the whole saved body, including controller and velocity. */
final class CheckMissileClocks {
    private final Map<String, Integer> errors = new LinkedHashMap<>();
    private int kind, mode, step, ticks, samples, reloads;

    private void mismatch(String field, Object expected, Object actual) {
        String key = field + "/" + mode;
        if (errors.merge(key, 1, Integer::sum) == 1)
            System.err.println("missile " + kind + " step=" + step + " " + key + " Rust=" + expected + " JAR=" + actual);
    }

    private byte[] record(String name, DataInputStream in, byte[] actual) throws IOException {
        var rust = in.readNBytes(in.readUnsignedShort());
        int diff = Arrays.mismatch(rust, actual);
        if (diff != -1) {
            String label = name + "@" + diff;
            mismatch(label, HexFormat.of().formatHex(rust), HexFormat.of().formatHex(actual));
        }
        return rust;
    }

    private Unit snapshot(DataInputStream in, Unit unit) throws IOException {
        samples++;
        var bytes = new ByteArrayOutputStream();
        var out = new DataOutputStream(bytes);
        unit.beforeWrite();
        unit.write(new Writes(out));
        var nativeBody = bytes.toByteArray();
        var rustBody = record("save", in, nativeBody);
        bytes.reset();
        out.writeInt(unit.id);
        out.writeByte(unit.classId());
        unit.writeSync(new Writes(out));
        record("sync", in, bytes.toByteArray());
        boolean nativeReload = mode == 2 && (step == 7 || step == 19 || step == 27)
            || mode == 3 && step == 19;
        if (!nativeReload) return unit;

        unit.remove();
        var restored = Vars.content.unit(kind).create(Team.crux);
        restored.id = unit.id;
        var data = new DataInputStream(new ByteArrayInputStream(rustBody));
        restored.read(new Reads(data));
        if (data.available() != 0 || !(restored.controller() instanceof MissileAI ai) || ai.shooter != null)
            throw new AssertionError("missile after native reload " + kind);
        restored.add();
        restored.updateLastPosition();
        reloads++;
        return restored;
    }

    private void flight(DataInputStream in) throws Exception {
        int bullet = in.readShort();
        kind = in.readShort();
        int id = in.readInt();
        mode = in.readUnsignedByte();
        Groups.clear();
        Vars.state = new GameState();
        Vars.indexer = new mindustry.ai.BlockIndexer();
        Time.clear();
        Time.setInternalTime(240);
        Time.time = 240;
        Time.delta = 1;
        var owner = Vars.content.unit(45).create(Team.crux);
        owner.set(64, 64);
        var next = mindustry.entities.EntityGroup.class.getDeclaredField("lastId");
        next.setAccessible(true);
        next.setInt(null, id);
        Vars.content.bullet(bullet).create(mode == 0 ? null : owner, Team.crux, 128, 128, 27);
        Unit missile = Groups.unit.index(0);
        if (missile.id != id || missile.type.id != kind || Groups.unit.size() != 1)
            throw new AssertionError("wrong missile at launch " + kind);
        if (mode == 3) {
            var clock = (TimedKillc)missile;
            clock.lifetime(62.375f);
            clock.time(6.13f);
        }
        missile.updateLastPosition();
        for (step = 1; step <= 450; step++) {
            ticks++;
            Time.delta = step % 2 == 1 ? 1.2f : 1.8f;
            owner.aimX = step < 15 ? 250 : 78;
            owner.aimY = step < 15 ? 45 : 264;
            Time.update();
            if (!missile.dead) {
                Groups.unit.updatePhysics();
                missile.update();
            }
            boolean alive = in.readBoolean();
            if (alive == missile.dead) mismatch("alive", alive, !missile.dead);
            if (!alive) break;
            var time = (TimedKillc)missile;
            float[] actual = {missile.x, missile.y, missile.vel.x, missile.vel.y,
                missile.rotation, time.time(), time.lifetime()};
            String[] fields = {"x", "y", "vx", "vy", "angle", "age", "lifetime"};
            for (int i = 0; i < actual.length; i++) {
                float rust = in.readFloat();
                if (i >= 5 ? rust != actual[i] : !(Math.abs(rust - actual[i]) <= 0.0005f))
                    mismatch(fields[i], rust, actual[i]);
            }
            switch (step) {
                case 1, 7, 11, 19, 27, 33, 74, 143, 215 -> missile = snapshot(in, missile);
            }
        }
        if (step > 450 || !missile.dead || missile.isAdded()) throw new AssertionError("unterminated missile");
        Groups.clear();
    }

    static void run(String folder) throws Exception {
        var trace = new CheckMissileClocks();
        var path = Path.of(folder, "clock-" + Version.buildString() + ".bin");
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))) {
            for (int i = 0; i < 28; i++) trace.flight(in);
            if (in.read() != -1) throw new AssertionError("trailing clock trace");
        }
        String summary = " frames=" + trace.ticks + " samples=" + trace.samples + " reloads=" + trace.reloads;
        if (!trace.errors.isEmpty() || trace.ticks != 3227 || trace.samples != 192 || trace.reloads != 28)
            throw new AssertionError(summary + " " + trace.errors);
        System.out.println("OK fractional missiles" + summary);
    }
}
