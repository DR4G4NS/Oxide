import java.io.IOException;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.gen.Unit;

/** One observer checks all eight manual waves against the streamed map. */
final class BenchWaves {
    private record Position(float x, float y) {}
    private final TreeMap<String, Integer> expected = new TreeMap<>(), seen = new TreeMap<>();
    private final TreeMap<String, Integer> disabled = new TreeMap<>();
    private final TreeSet<Integer> phases = new TreeSet<>();
    private final HashMap<Integer, Position> starts = new HashMap<>();
    private final HashSet<Integer> moved = new HashSet<>(), transientIds = new HashSet<>();
    private final HashSet<Integer> deaths = new HashSet<>(), destroyed = new HashSet<>();
    private int spawns, samples;

    void map() throws IOException {
        var rules = Vars.state.rules;
        if (rules.attackMode || !rules.waves || rules.waveTimer || Vars.state.wave != 1) {
            throw new IOException("expected a fresh, manually advanced sandbox");
        }
        for (var tile : Vars.world.tiles) {
            if (tile.overlay() != Blocks.spawn) continue;
            spawns++;
            for (var group : rules.spawns) {
                if (group.spawn != -1 && group.spawn != tile.pos()) continue;
                var table = group.type.supportsEnv(rules.env) ? expected : disabled;
                for (int wave = 0; wave < 8; wave++) {
                    int n = group.getSpawned(wave);
                    if (n > 0) table.merge(group.type.name, n, Integer::sum);
                }
            }
        }
        if (expected.isEmpty()) throw new IOException("missing map spawns");
    }

    synchronized void phase(int wave) {
        phases.add(wave);
    }

    synchronized void observe(Unit unit) throws IOException {
        if (unit.team != Vars.state.rules.waveTeam) return;
        if (!unit.type.supportsEnv(Vars.state.rules.env)) {
            // A snapshot can land between spawning the unit and its first update.
            if (!disabled.containsKey(unit.type.name)) throw new IOException("unexpected " + unit.type.name);
            transientIds.add(unit.id);
            return;
        }
        unit.snapSync();
        if (!Float.isFinite(unit.x) || !Float.isFinite(unit.y)) throw new IOException("invalid enemy position");
        samples++;
        var start = starts.get(unit.id);
        if (start == null) {
            starts.put(unit.id, new Position(unit.x, unit.y));
            seen.merge(unit.type.name, 1, Integer::sum);
        } else if (unit.dst2(start.x, start.y) >= 1f) {
            moved.add(unit.id);
        }
    }

    synchronized void rejected(int id) {
        if (!deaths.add(id)) throw new AssertionError("duplicate rejection " + id);
    }

    synchronized void removed(int id) {
        destroyed.add(id);
    }

    private static String composition(Map<String, Integer> counts) {
        var text = new StringJoiner(",");
        counts.forEach((name, count) -> text.add(name + "=" + count));
        return counts.isEmpty() ? "-" : text.toString();
    }

    synchronized void report() {
        if (!expected.equals(seen)) throw new AssertionError("expected " + expected + ", observed " + seen);
        if (deaths.size() != disabled.values().stream().mapToInt(n -> n).sum()
                || !destroyed.containsAll(deaths) || !deaths.containsAll(transientIds)
                || !Collections.disjoint(starts.keySet(), deaths)) {
            throw new AssertionError("disabled " + disabled + ", deaths " + deaths + ", removals " + destroyed);
        }
        var indices = new StringJoiner(",");
        for (int phase : phases) indices.add(Integer.toString(phase));
        System.out.printf("WAVES %s %d %s %s %d %d %d %d %d%n", indices, spawns, composition(seen),
            composition(disabled), deaths.size(), transientIds.size(), starts.size(), moved.size(), samples);
    }
}
