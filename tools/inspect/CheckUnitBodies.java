import arc.Core;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;

/** Decode both generated formats for every registered unit, including internal types. */
public final class CheckUnitBodies {
    static void check(DataInputStream records, int id, int classId, boolean sync, Path dir) throws IOException {
        int length = records.readInt();
        byte[] bytes = records.readNBytes(length);
        if (bytes.length != length) throw new EOFException();
        var in = new DataInputStream(new ByteArrayInputStream(bytes));
        var type = Vars.content.unit(id);
        var unit = type.create(Team.crux);
        String label = type.name + " " + (sync ? "sync" : "save");
        if (unit.classId() != classId)
            throw new AssertionError(label + " Rust class=" + classId + " JAR=" + unit.classId());
        try {
            if (sync) {
                unit.readSync(Reads.get(in));
                unit.snapSync();
            } else {
                unit.read(Reads.get(in));
            }
        } catch (Throwable cause) {
            throw new AssertionError(label + " failed with " + in.available() + " bytes left", cause);
        }
        if (in.available() != 0 || unit.type != type || unit.team != Team.crux
            || unit.flag != 7.0 || unit.health != type.health || unit.mounts.length != type.weapons.size
            || unit.x != 32f || unit.y != 56f || unit.vel.x != 1.25f || unit.vel.y != -0.75f)
            throw new AssertionError(label + " trailing=" + in.available() + " type=" + unit.type
                + " flag=" + unit.flag + " hp=" + unit.health + " mounts=" + unit.mounts.length
                + " team=" + unit.team + " xy=" + unit.x + "," + unit.y + " vel=" + unit.vel);
        if (unit.abilities.length != type.abilities.size) throw new AssertionError(label + " abilities");
        for (int i = 0; i < unit.abilities.length; i++) {
            if (unit.abilities[i].data != i + 0.25f) throw new AssertionError(label + " ability " + i);
        }
        if (type.itemCapacity > 0 && (unit.stack.amount != 3 || unit.stack.item.id != 1))
            throw new AssertionError(label + " stack=" + unit.stack);
        if (unit.getDuration(mindustry.content.StatusEffects.dynamic) != 48f)
            throw new AssertionError(label + " dynamic status");
        if (unit instanceof TimedKillUnit missile && Math.abs(missile.time - 12f) > 0.001f)
            throw new AssertionError(label + " missile age=" + missile.time);
        if (!sync) {
            // Exercise each official writer too. Rust must consume the entire record.
            try (var out = new DataOutputStream(Files.newOutputStream(dir.resolve("jar-" + id + ".unit")))) {
                unit.write(arc.util.io.Writes.get(out));
            }
        }
    }

    static void empty(DataInputStream records, int id, int classId, boolean sync, Path dir) throws IOException {
        int length = records.readInt();
        var bytes = new ByteArrayInputStream(records.readNBytes(length));
        var in = Reads.get(new DataInputStream(bytes));
        var u = (Unit)EntityMapping.map(classId).get();
        if (sync) u.readSync(in); else u.read(in);
        int item = (id + 1) % 22;
        if (bytes.available() != 0 || u.type.id != id || u.stack.amount != 0 || u.item().id != item
            || u.senseObject(mindustry.logic.LAccess.firstItem) != null || u.sense(u.item()) != 0)
            throw new AssertionError("empty " + id + " stack=" + u.stack + " sync=" + sync);
        if (!sync) {
            u.addItem(Vars.content.item(item), 1);
            u.clearItem();
            try (var out = new DataOutputStream(Files.newOutputStream(dir.resolve("empty-" + id + ".unit")))) {
                u.write(arc.util.io.Writes.get(out));
            }
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        Vars.headless = true;
        Core.app = new arc.mock.MockApplication();
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new GameState();
        Vars.content.init();
        Vars.world = new World();
        Vars.net = new Net(null);
        Vars.player = Player.create();
        Groups.init();
        Vars.world.resize(40, 40).fill();
        Vars.indexer = new BlockIndexer();
        Vars.controlPath = new ControlPathfinder();
        Vars.pathfinder = new Pathfinder();
        int count = Vars.content.units().size;
        try (var in = new DataInputStream(Files.newInputStream(Path.of(args[0], "all-units.bin")))) {
            for (int id = 0; id < count; id++) {
                if (in.readShort() != id) throw new AssertionError("unit order " + id);
                int classId = in.readUnsignedByte();
                check(in, id, classId, false, Path.of(args[0]));
                check(in, id, classId, true, Path.of(args[0]));
                empty(in, id, classId, false, Path.of(args[0]));
                empty(in, id, classId, true, Path.of(args[0]));
            }
            if (in.read() != -1) throw new AssertionError("extra unit entries");
        }
        CheckUnitFocus.verify(Path.of(args[0]));
        System.out.println("OK unit bodies types=" + count + " complete save and sync emptyStacks=" + (2*count));
    }
}
