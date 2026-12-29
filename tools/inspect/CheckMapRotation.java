import arc.Core;
import arc.math.Mathf;
import arc.math.Rand;
import arc.util.Strings;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import java.util.zip.CRC32;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Gamemode;
import mindustry.maps.Map;
import mindustry.maps.Maps;

/** Drive the real Maps catalog and shuffle provider without a statistical test. */
public final class CheckMapRotation {
    // Leave all positions in order, except that the candidate at 'first'
    // swaps places with position zero during the Fisher-Yates shuffle.
    static final class Front extends Rand {
        int first;
        @Override public int nextInt(int bound) {
            return bound == first + 1 ? 0 : bound - 1;
        }
    }

    static String key(Map map) {
        if (map == null) return "";
        String stem = map.file.nameWithoutExtension();
        return map.custom && map.file.parent().name().equals("local") ? "local/" + stem : stem;
    }

    static void require(boolean pass, String context) {
        if (!pass) throw new AssertionError(context);
    }

    static void names(DataInputStream input) throws IOException {
        for (int n = 0; n < 20; n++) {
            String[] queries = { input.readUTF(), input.readUTF(), input.readUTF() };
            String id = input.readUTF();
            Map file = Vars.maps.all().find(m -> id.equals(key(m)));
            require(file != null, id);
            CRC32 crc = new CRC32();
            crc.update(file.file.readBytes());
            require((int)crc.getValue() == input.readInt(), "wrong bytes for " + id);
            for (String query : queries) {
                String text = Strings.stripColors(query).replace('_', ' ');
                Map match = Vars.maps.all().find(m -> text.equalsIgnoreCase(m.plainName().replace('_', ' ')));
                require(match == file, query + " resolved to " + key(match) + ", wanted " + id);
            }
        }
    }

    public static void main(String[] args) throws Exception {
        Path root = Path.of(args[0]);
        Version.init();
        Core.files = new arc.mock.MockFiles();
        mindustry.graphics.CacheLayer.init();
        CheckWorldSave.setup(root.resolve("maps"));
        Vars.mods = new mindustry.mod.Mods();
        Vars.maps.load();
        require(Vars.maps.defaultMaps().size == 18 && Vars.maps.customMaps().size == 2,
            "wrong map count " + Vars.maps.all());
        require(Vars.maps.getShuffleMode() == Maps.ShuffleMode.all, "initial shuffle");
        var installed = Vars.maps.all().copy();
        var random = new Front();
        Mathf.rand = random;
        int pools = 0, draws = 0, queued = 0;
        try (var input = new DataInputStream(new BufferedInputStream(Files.newInputStream(root.resolve("rotation.bin"))))) {
            for (int custom = 0; custom <= 2; custom++) {
                Vars.maps.all().clear();
                for (Map m : installed) {
                    if (!m.custom || custom == 2 || (custom == 1 && key(m).equals("local/first"))) {
                        Vars.maps.all().add(m);
                    }
                }
                if (custom == 2) names(input);
                int count = Vars.maps.all().size;
                for (int i = 0; i < (count + 1) * 20; i++) {
                    String id = input.readUTF();
                    Map previous = Vars.maps.all().find(m -> id.equals(key(m)));
                    require(id.equals(key(previous)), "missing previous map " + id);
                    Gamemode mode = Gamemode.valueOf(input.readUTF());
                    Vars.maps.setShuffleMode(Maps.ShuffleMode.valueOf(input.readUTF()));
                    String expected = input.readUTF();
                    Set<String> actual = new TreeSet<>();
                    for (random.first = 0; random.first < count; random.first++) {
                        Map map = Vars.maps.getShuffleMode().next(mode, previous);
                        if (map != null) actual.add(key(map));
                        draws++;
                    }
                    require(expected.equals(String.join(",", actual)),
                        mode + " " + Vars.maps.getShuffleMode() + " after " + id + ": " + expected + " vs " + actual);
                    pools++;
                }
                Vars.maps.setShuffleMode(Maps.ShuffleMode.none);
                var pending = Vars.maps.all().first();
                Vars.maps.setNextMapOverride(pending);
                require(Vars.maps.getShuffleMode().next(Gamemode.survival, pending) == null, "host override");
                require(Vars.maps.getNextMap(Gamemode.pvp, pending) == pending, "lost override");
                require(Vars.maps.getNextMap(Gamemode.pvp, pending) == null, "repeated override");
                queued++;
            }
            require(input.read() == -1, "extra rotation records");
        }
        System.out.println("OK rotation build=" + Version.buildString() + " maps=20 names=60 pools=" + pools
            + " draws=" + draws + " overrides=" + queued);
    }
}
