import arc.Core;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import java.util.zip.InflaterInputStream;
import mindustry.Vars;
import mindustry.core.NetClient;
import mindustry.core.Version;
import mindustry.game.Rules;
import mindustry.game.SpawnGroup;
import mindustry.io.JsonIO;
import mindustry.io.SaveIO;
import mindustry.world.Tile;

/** Compare the built-in map, a client stream and a new native save by tile coordinate. */
public final class CheckCatalog {
    static int maps, centers, errors, groups, goals, edges, units, checkpoints;
    static long cells, amounts, fluids;
    static String name;
    static final Map<String, Integer> differences = new TreeMap<>();
    static final Set<String> first = new HashSet<>();
    static void report(String kind, Tile tile, String detail) {
        differences.merge(kind, 1, Integer::sum);
        if (first.add(name + "/" + kind) && first.size() <= 32)
            System.err.println(name + " " + tile.x + "," + tile.y + " " + kind + " " + detail);
        errors++;
    }

    static long terrain(Tile t) {
        return ((long) t.floorID() << 32) | ((long) t.overlayID() << 16) | t.blockID();
    }
    static long data(Tile t) {
        return (Integer.toUnsignedLong(t.extraData) << 24) | ((long) (t.floorData & 255) << 16)
            | ((t.overlayData & 255) << 8) | (t.data & 255);
    }
    static long building(Tile t) {
        if (t.build == null)
            return -1;
        return (Integer.toUnsignedLong(t.build.pos()) << 16) | ((t.build.rotation & 255) << 8)
            | t.build.team.id;
    }
    static String group(SpawnGroup group) {
        // SpawnGroup.read maps an omitted effect to StatusEffects.none.
        // Built-in wave definitions may use null for the same empty effect.
        var copy = group.copy();
        if (copy.effect == mindustry.content.StatusEffects.none)
            copy.effect = null;
        return JsonIO.write(copy);
    }
    static void rule(String pass, String key, Object before, Object after) {
        if (Objects.equals(before, after))
            return;
        differences.merge(pass + "/" + key, 1, Integer::sum);
        if (first.add(name + "/" + key) && first.size() <= 32) {
            System.err.println(name + " " + pass + "/" + key + " " + before + " vs " + after);
        }
        errors++;
    }
    static int[] links(Tile tile) {
        var building = tile.build;
        if (building == null || !tile.isCenter() || building.power == null || building.power.links.isEmpty())
            return null;
        return building.power.links.toArray();
    }
    record SavedUnit(int id, int type, int team, float x, float y, float health, float shield, float rotation,
        double flag) {}
    static Map<SavedUnit, Integer> unitState(boolean ids) {
        var result = new HashMap<SavedUnit, Integer>();
        for (var unit : mindustry.gen.Groups.unit) {
            result.merge(new SavedUnit(ids ? unit.id : 0, unit.type.id, unit.team.id, unit.x, unit.y,
                             unit.health, unit.shield, unit.rotation, unit.flag),
                1, Integer::sum);
        }
        return result;
    }
    static int[] items(Tile tile) {
        if (tile.build.items == null)
            return null;
        int[] values = new int[Vars.content.items().size];
        for (int item = 0; item < values.length; item++) values[item] = tile.build.items.get(item);
        return values;
    }
    static float[] liquids(Tile tile) {
        if (tile.build.liquids == null)
            return null;
        float[] values = new float[Vars.content.liquids().size];
        for (var liquid : Vars.content.liquids()) values[liquid.id] = tile.build.liquids.get(liquid);
        return values;
    }
    static class MapState {
        final boolean ids;
        final Map<SavedUnit, Integer> saved;
        final Rules rules = Vars.state.rules;
        final String objectives = JsonIO.write(rules.objectives);
        final String[] waves = rules.spawns.map(CheckCatalog::group).toArray(String.class);
        final int w = Vars.world.width(), h = Vars.world.height();
        final long[] layer = new long[w * h], bits = new long[w * h], owner = new long[w * h];
        final float[] hp = new float[w * h];
        final int[][] power = new int[w * h][];
        final int[][] storage = new int[w * h][];
        final float[][] fluid = new float[w * h][];
        final boolean[] on = new boolean[w * h];
        final float[] charge = new float[w * h];
        MapState(int version) {
            // LegacySaveVersion2 creates new IDs. Starting with Save6,
            // compare the serialized IDs as well as the saved unit fields.
            ids = version >= 6;
            saved = unitState(ids);
            for (int i = 0; i < w * h; i++) {
                Tile t = Vars.world.tile(i % w, i / w);
                layer[i] = terrain(t);
                bits[i] = data(t);
                owner[i] = building(t);
                if (t.build != null && t.isCenter()) {
                    centers++;
                    hp[i] = t.build.health;
                    on[i] = t.build.enabled;
                    storage[i] = items(t);
                    fluid[i] = liquids(t);
                    if (storage[i] != null)
                        for (var n : storage[i]) amounts += n;
                    if (fluid[i] != null)
                        for (var n : fluid[i])
                            if (n != 0)
                                fluids++;
                    if (t.build.power != null)
                        charge[i] = t.build.power.status;
                    power[i] = links(t);
                    if (power[i] != null)
                        edges += power[i].length;
                }
            }
            cells += w * h;
            units += mindustry.gen.Groups.unit.size();
            groups += waves.length;
            goals += rules.objectives.all.size;
        }
        void compare(String pass) {
            var actual = Vars.state.rules;
            // On a join, units arrive separately in entity snapshots.
            if (pass.equals("save") || pass.equals("checkpoint"))
                rule(pass, "units", saved, unitState(ids));
            rule(pass, "defaultTeam", rules.defaultTeam, actual.defaultTeam);
            rule(pass, "waveTeam", rules.waveTeam, actual.waveTeam);
            rule(pass, "winWave", rules.winWave, actual.winWave);
            rule(pass, "waveSpacing", rules.waveSpacing, actual.waveSpacing);
            rule(pass, "ambientLight", rules.ambientLight, actual.ambientLight);
            rule(pass, "objectives", objectives, JsonIO.write(actual.objectives));
            rule(pass, "spawns", waves.length, actual.spawns.size);
            if (waves.length == actual.spawns.size) {
                for (int index = 0; index < waves.length; index++) {
                    rule(pass, "group", waves[index], group(actual.spawns.get(index)));
                }
            }
            if (Vars.world.width() != w || Vars.world.height() != h)
                throw new AssertionError(name + " " + pass + " dimensions");
            for (int i = 0; i < w * h; i++) {
                Tile t = Vars.world.tile(i % w, i / w);
                if (layer[i] != terrain(t))
                    report(pass + "/terrain", t, layer[i] + " vs " + terrain(t) + " " + t.block().name);
                if (bits[i] != data(t))
                    report(pass + "/data", t, bits[i] + " vs " + data(t) + " " + t.block().name);
                if (owner[i] != building(t))
                    report(pass + "/owner", t, owner[i] + " vs " + building(t) + " " + t.block().name);
                if (t.build != null && t.isCenter()) {
                    if (on[i] != t.build.enabled)
                        report(pass + "/enabled", t,
                            t.block().name + " " + t.build.team.id + " " + on[i] + " vs " + t.build.enabled);
                    int[] item = items(t);
                    float[] liquid = liquids(t);
                    if (!Arrays.equals(storage[i], item))
                        report(pass + "/items-" + t.block().name, t,
                            Arrays.toString(storage[i]) + " vs " + Arrays.toString(item));
                    if (!Arrays.equals(fluid[i], liquid))
                        report(pass + "/liquid-" + t.block().name, t,
                            Arrays.toString(fluid[i]) + " vs " + Arrays.toString(liquid));
                    if (t.build.power != null && charge[i] != t.build.power.status)
                        report(
                            pass + "/charge-" + t.block().name, t, charge[i] + " vs " + t.build.power.status);
                }
                int[] after = links(t);
                if (!Arrays.equals(power[i], after))
                    report(pass + "/links", t,
                        Arrays.toString(power[i]) + " vs " + Arrays.toString(after) + " " + t.block().name);
                if (t.build != null && t.isCenter() && hp[i] != t.build.health)
                    report(pass + "/health", t, hp[i] + " vs " + t.build.health + " " + t.block().name);
            }
        }
    }

    static void check(Path root, int i) throws IOException {
        try (var input = new InflaterInputStream(Vars.class.getResourceAsStream("/" + name))) {
            SaveIO.load(input, Vars.world.context);
        }
        int version;
        try (var input =
                 new DataInputStream(new InflaterInputStream(Vars.class.getResourceAsStream("/" + name)))) {
            input.readInt();
            version = input.readInt();
        }
        var original = new MapState(version);
        var checkpoint = CheckCheckpoint.required(name) ? new CheckCheckpoint() : null;
        Vars.logic.reset();
        CheckMapEdits.join(root.resolve(i + ".net"));
        original.compare("join");
        CheckWorldSave.load(root.resolve(i + ".save"));
        original.compare("save");
        if (checkpoint != null) {
            checkpoint.compare("save");
            CheckWorldSave.load(root.resolve(i + ".restored"));
            original.compare("checkpoint");
            checkpoint.compare("checkpoint");
            checkpoints++;
        }
        maps++;
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        Path root = Path.of(args[0]);
        String profile = Files.readString(root.resolve("catalog.profile"));
        if (!profile.equals(Version.buildString())) throw new AssertionError("Rust profile " + profile + " for " + Version.buildString());
        CheckWorldSave.setup(root);
        Vars.netClient = new NetClient();
        Vars.mods = new mindustry.mod.Mods();
        Core.files = new arc.mock.MockFiles();
        var paths = Files.readAllLines(root.resolve("catalog.txt"));
        if (paths.size() != 114 || new HashSet<>(paths).size() != 114)
            throw new AssertionError("map catalog");
        for (int i = 0; i < paths.size(); i++) {
            name = paths.get(i);
            try {
                check(root, i);
            } catch (Exception | AssertionError failure) {
                System.err.println("FAIL " + i + " " + name + " " + failure);
                if (errors < 10)
                    failure.printStackTrace();
                errors++;
            }
        }
        int required = System.getenv("OXIDE_EXHAUSTIVE_CHECKPOINTS") == null ? 4 : paths.size();
        if (checkpoints != required || errors != 0 || maps != paths.size() || cells != 19586152 || centers != 718732)
            throw new AssertionError("catalog errors=" + errors + " maps=" + maps + " cells=" + cells
                + " buildings=" + centers + " checkpoints=" + checkpoints + " diffs=" + differences);
        System.out.println("OK catalog build=" + Version.buildString() + " maps=" + maps + " tiles=" + cells
            + " buildings=" + centers + " groups=" + groups + " objectives=" + goals + " edges=" + edges
            + " units=" + units + " items=" + amounts + " liquids=" + fluids + " checkpoints=" + checkpoints + " profile=" + profile);
    }
}
