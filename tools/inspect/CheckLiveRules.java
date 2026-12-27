import arc.Core;
import arc.struct.StringMap;
import arc.util.serialization.JsonReader;
import arc.util.serialization.JsonValue;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.HashSet;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.*;
import mindustry.gen.SetRulesCallPacket;
import mindustry.io.JsonIO;
import mindustry.net.ArcNetProvider;

/** Compare the complete typed projection for every manifest rule. */
public final class CheckLiveRules {
    private static final ArcNetProvider.PacketSerializer codec = new ArcNetProvider.PacketSerializer();

    private static void compare(String key, JsonValue wanted, JsonValue actual) {
        if (wanted != null && actual != null) {
            if (wanted.isObject() && actual.isObject()) {
                for (var row : wanted) compare(key + "." + row.name, row, actual.get(row.name));
                for (var row : actual) if (!wanted.has(row.name)) compare(key + "." + row.name, null, row);
                return;
            }
            if (wanted.isArray() && actual.isArray() && wanted.size == actual.size) {
                for (int i = 0; i < wanted.size; i++) compare(key + "[" + i + "]", wanted.get(i), actual.get(i));
                return;
            }
            if (wanted.isNumber() && actual.isNumber() && wanted.asDouble() == actual.asDouble()) return;
            if (wanted.type() == actual.type() && wanted.toString().equals(actual.toString())) return;
        }
        throw new AssertionError(key + " JAR=" + wanted + " Rust=" + actual);
    }

    private static Rules hosted(String input, Gamemode mode) {
        Vars.state.rules = new Rules();
        var map = new mindustry.maps.Map(null, 32, 32, StringMap.of("rules", input), false, 1);
        var rules = map.applyRules(mode);
        rules.logicUnitBuild = rules.logicUnitDeconstruct = rules.reactorExplosions = false;
        return rules;
    }

    private static void match(String label, Rules expected, Rules decoded) {
        var reader = new JsonReader();
        compare(label, reader.parse(JsonIO.write(expected)), reader.parse(JsonIO.write(decoded)));
    }

    private static void checkPlanets(String table) {
        var names = new HashSet<String>();
        for (String row : table.split("\n")) {
            if (row.startsWith("#")) continue;
            String[] cols = row.split("\t");
            var planet = Vars.content.planets().find(p -> p.name.equals(cols[0]));
            if (!names.add(cols[0]) || planet == null || planet.sectors.size != Integer.parseInt(cols[1]))
                throw new AssertionError("planet " + row);
        }
        if (names.size() != Vars.content.planets().size) throw new AssertionError("missing planet");
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Vars.waves = new Waves();
        Core.files = new arc.mock.MockFiles();
        var fields = new HashSet<String>();
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0], "rules.bin"))))) {
            checkPlanets(in.readUTF());
            for (int i = 0; i < 118; i++) {
                var key = in.readUTF();
                if (!fields.add(key)) throw new AssertionError("repeated " + key);
                var mode = Gamemode.all[i % Gamemode.all.length];
                var fresh = hosted(in.readUTF(), mode);
                match(key + "/map", fresh, JsonIO.read(Rules.class, in.readUTF()));

                var expected = hosted(in.readUTF(), mode);
                JsonIO.read(expected, in.readUTF());
                int length = in.readUnsignedShort();
                var frame = ByteBuffer.wrap(in.readNBytes(length));
                var packet = (SetRulesCallPacket)codec.read(frame);
                if (frame.hasRemaining() || frame.limit() != length) throw new AssertionError("bad frame " + key);
                packet.handled();
                match(key + "/SetRules", expected, packet.rules);
                match(key + "/load", expected, JsonIO.read(Rules.class, in.readUTF()));
                if (!expected.mode().name().equals(in.readUTF())) throw new AssertionError(key + " mode");
            }
            if (in.read() != -1) throw new AssertionError("trailing data");
        }
        System.out.println("OK live rules build=" + Version.buildString() + " maps=" + fields.size()
            + " frames=" + fields.size() + " reloads=" + fields.size() + " planets=" + Vars.content.planets().size);
    }
}
