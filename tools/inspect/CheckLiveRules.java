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

    static Rules hosted(String input, Gamemode mode) {
        Vars.state.rules = new Rules();
        var map = new mindustry.maps.Map(null, 32, 32, StringMap.of("rules", input), false, 1);
        var rules = map.applyRules(mode);
        rules.logicUnitBuild = rules.logicUnitDeconstruct = rules.reactorExplosions = false;
        return rules;
    }

    static void match(String label, Rules expected, Rules decoded) {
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

    private static int messages(Path path) throws IOException {
        Vars.logicVars = new mindustry.logic.GlobalVars();
        Vars.logicVars.init();
        int count = 0;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(path.resolve("messages.bin"))))) {
            for (; count < 250; count++) {
                String source = in.readUTF();
                boolean privileged = in.readBoolean();
                Vars.state.rules.mission = "previous mission";
                Vars.state.rules.allowLogicData = in.readBoolean();
                var asm = mindustry.logic.LAssembler.assemble(source, privileged);
                Vars.state.rules.allowLogicData = !Vars.state.rules.allowLogicData;
                var exec = new mindustry.logic.LExecutor();
                exec.load(asm);
                int size = in.readInt();
                if (size != asm.instructions.length) throw new AssertionError("assembly " + source);
                for (int i = 0; i < size; i++) exec.runOnce();
                for (String key : new String[]{"before", "after", "result"}) {
                    var slot = asm.vars.get(key);
                    double actual = slot == null ? Double.NaN : slot.num();
                    if (Double.compare(actual, in.readDouble()) != 0) throw new AssertionError(key + " " + source);
                }
                if (!in.readUTF().equals(exec.textBuffer.toString()) || !in.readUTF().equals(Vars.state.rules.mission))
                    throw new AssertionError("mission=" + Vars.state.rules.mission + " " + source);
            }
            if (in.read() != -1) throw new AssertionError("extra message data");
        }
        return count;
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
            for (var mode : Gamemode.all) {
                for (int i = 0; i < 6; i++) {
                    var source = in.readUTF();
                    if (JsonIO.read(Rules.class, source).editor != in.readBoolean())
                        throw new AssertionError("native editor flag " + source);
                    match(mode + "/editor/" + i, hosted(source, mode),
                        JsonIO.read(Rules.class, in.readUTF()));
                }
            }
            if (in.read() != -1) throw new AssertionError("trailing data");
        }
        int messageCount = messages(Path.of(args[0]));
        CheckLogicRules.check(Path.of(args[0]));
        CheckTeamEdits.check(Path.of(args[0]));
        CheckPacketSizes.check(Path.of(args[0]));
        System.out.println("OK live rules build=" + Version.buildString() + " maps=" + fields.size()
            + " frames=" + fields.size() + " reloads=" + fields.size() + " planets=" + Vars.content.planets().size
            + " messages=" + messageCount + " editor=" + (6 * Gamemode.all.length));
    }
}
