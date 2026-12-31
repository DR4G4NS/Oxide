import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Planets;
import mindustry.core.GameState;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.distribution.ItemBridge.ItemBridgeBuild;
import mindustry.world.blocks.distribution.Sorter.SorterBuild;

/** Forward through each transport block into the same live core module.
 * Compare production and objective counters even when an item is burned. */
public final class CheckCoreRoutes {
    private static final int[] materials = {0, 1, 4};
    private static final Map<String, Integer> mismatches = new LinkedHashMap<>();
    private static int cases, ticks, bodies, arrivals;
    private static String route;
    private static int tick;

    private static void equal(String field, int expected, int actual) {
        if (expected == actual) return;
        String key = route + " " + field;
        if (mismatches.merge(key, 1, Integer::sum) == 1)
            System.err.println(key + " tick=" + tick + " Rust=" + expected + " JAR=" + actual);
    }

    private static Building put(int x, int id) {
        return CheckCoreStorage.put(x, 16, Vars.content.block(id), Team.sharded);
    }

    private static void trace(DataInputStream in) throws Exception {
        int id = in.readShort(), base = in.readShort();
        boolean linked = in.readBoolean();
        route = Vars.content.block(id).name + " to " + Vars.content.block(base).name + " linked=" + linked;
        Vars.world.setGenerating(true);
        Groups.clear();
        Vars.state = new GameState();
        Vars.indexer = new BlockIndexer();
        Vars.state.set(GameState.State.playing);
        Vars.world.resize(40, 40).fill();
        for (int y = 0; y < 40; y++) for (int x = 0; x < 40; x++)
            Vars.world.tiles.set(x, y, new Tile(x, y, 33, 0, 0));
        Vars.world.setGenerating(false);
        var deltas = new CheckCampaign.Deltas(Planets.serpulo.sectors.get(170));
        Time.time = 0;
        Time.setInternalTime(0);
        int distance = switch (id) {
            case 262, 263, 277 -> 3;
            case 259, 279 -> 1;
            default -> 0;
        };
        var source = put(15 - distance, 412);
        var start = put(16 - distance, id);
        var path = distance == 0 ? List.of(start) : List.of(start, put(16, id));
        if (start instanceof ItemBridgeBuild bridge) bridge.link = path.get(1).pos();
        if (id == 264) ((SorterBuild)start).sortItem = Vars.content.item(0);
        int next = 17 + start.block.size / 2;
        var store = linked ? put(next, 345) : null;
        var core = put(next + (linked ? 2 : 0) + (Vars.content.block(base).size - 1) / 2, base);
        if (linked && store.items != core.items) throw new AssertionError(route + " unlinked");
        int cap = Team.sharded.core().storageCapacity;
        equal("capacity", in.readInt(), cap);
        core.items.clear();
        for (tick = 1; tick <= 480; tick++) {
            Time.delta = 1;
            Time.time = tick;
            Time.setInternalTime(tick);
            if (tick == 101 || tick == 271)
                for (var item : Vars.content.items()) core.items.set(item, tick == 101 ? cap - 1 : 0);
            Vars.state.rules.coreIncinerates = tick >= 181 && tick <= 270;
            var offered = Vars.content.item(materials[(tick - 1) / 40 % materials.length]);
            boolean ok = start.acceptItem(source, offered);
            equal("admission", in.readBoolean() ? 1 : 0, ok ? 1 : 0);
            if (ok) start.handleItem(source, offered);
            for (var part : path) {
                if (part.power != null) part.power.status = 1;
                part.update();
            }
            for (int index : materials) {
                var item = Vars.content.item(index);
                int counted = Vars.state.stats.coreItemCount.get(item);
                equal("stock", in.readInt(), core.items.get(item));
                equal("received", in.readInt(), counted);
                equal("balance", in.readInt(), deltas.core(item));
                equal("raw", in.readInt(), deltas.produced(item));
                if (tick == 480) arrivals += counted;
            }
            if (tick % 120 == 0) {
                for (var part : path) {
                    try {
                        CheckDucts.check(in, part, tick);
                    } catch (AssertionError error) {
                        if (mismatches.merge(route + " sync", 1, Integer::sum) == 1)
                            System.err.println(route + " " + error.getMessage());
                    }
                    bodies++;
                }
            }
            ticks++;
        }
        cases++;
    }

    public static void main(String[] args) throws Exception {
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        var path = Path.of(args[0], "core-routes-" + Version.buildString() + ".bin");
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))) {
            while (in.available() > 0) trace(in);
        }
        if (!mismatches.isEmpty()) throw new AssertionError(mismatches);
        System.out.println("OK core routes build=" + Version.buildString() + " cases=" + cases
            + " ticks=" + ticks + " bodies=" + bodies + " arrivals=" + arrivals);
    }
}
