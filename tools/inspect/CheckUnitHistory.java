import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.core.Version;
import mindustry.gen.*;

/** Decode each synthetic old record and its current Oxide save with generated readers. */
public final class CheckUnitHistory {
    record State(int type, int team, float x, float y, float rotation, float chassis, float elevation,
        float health, float shield, double flag, float vx, float vy, int item, int amount, boolean building) {
    }

    static State read(DataInputStream in, int type, int tag) throws IOException {
        int length = in.readInt();
        if (length < 2 || length > 8192)
            throw new IOException("Invalid unit body length");
        var bytes = in.readNBytes(length);
        var input = new DataInputStream(new ByteArrayInputStream(bytes));
        var unit = (Unit) EntityMapping.map(tag).get();
        unit.read(new Reads(input));
        if (bytes.length != length || input.read() != -1 || unit.type.id != type || unit.classId() != tag) {
            throw new IOException("Invalid unit framing or type");
        }
        return new State(unit.type.id, unit.team.id, unit.x, unit.y, unit.rotation,
            unit instanceof Mechc mech ? mech.baseRotation() : 0f, unit.elevation, unit.health, unit.shield,
            unit.flag, unit.vel.x, unit.vel.y, unit.stack.item.id, unit.stack.amount, unit.updateBuilding);
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckWorldSave.setup(Path.of(args[0]));
        var types = new HashSet<Integer>();
        var classes = new HashSet<Integer>();
        int count = 0;
        try (var in = new DataInputStream(
                 new BufferedInputStream(Files.newInputStream(Path.of(args[0], "unit-history.bin"))))) {
            for (int tag; (tag = in.read()) >= 0;) {
                int type = in.readShort(), revision = in.readShort();
                try {
                    var original = read(in, type, tag);
                    var saved = read(in, type, tag);
                    if (!original.equals(saved))
                        throw new AssertionError(original + " vs " + saved);
                } catch (Exception | AssertionError e) {
                    throw new AssertionError("type=" + type + " class=" + tag + " revision=" + revision, e);
                }
                types.add(type);
                classes.add(tag);
                count++;
            }
        }
        System.out.println("OK unit history build=" + Version.buildString() + " types=" + types.size()
            + " classes=" + classes.size() + " bodies=" + count);
    }
}
