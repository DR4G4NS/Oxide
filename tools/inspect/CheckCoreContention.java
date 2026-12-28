import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.io.JsonIO;
import mindustry.world.blocks.sandbox.ItemSource.ItemSourceBuild;

/** Competing sources and producers in a real Groups.build pass. Anchor
 * local stocks as well as the sector's production and departure ledger. */
public final class CheckCoreContention {
    private static final int[][] orders = {{0,1,2,3,4,5}, {5,4,3,2,1,0}, {1,3,5,2,0,4}};
    private static final int[][] sites = {{17,20}, {18,20}, {20,23}, {20,22}, {22,20}, {20,17}};
    private static final Map<String, Integer> errors = new LinkedHashMap<>();
    private static int cases, ticks, bodies, arrivals, tick;
    private static String label;

    private static void mismatch(String field, String message) {
        String key = label + " " + field;
        if (errors.merge(key, 1, Integer::sum) == 1)
            System.err.println(key + " tick=" + tick + " " + message);
    }

    private static void equal(String field, int expected, int actual) {
        if (expected != actual) mismatch(field, "Rust=" + expected + " JAR=" + actual);
    }

    private static void trace(DataInputStream in) throws Exception {
        int order = in.readUnsignedByte();
        var item = Vars.content.item(in.readShort());
        label = item.name + " order=" + order;
        Vars.world.setGenerating(true);
        Groups.clear();
        CheckShipping.init();
        for (int y = 17; y <= 18; y++) for (int x = 20; x <= 21; x++)
            Vars.world.tile(x, y).setOverlay(Vars.content.block(167));
        Vars.world.setGenerating(false);
        CheckCampaign.loadWorld();
        var home = CheckShipping.live;
        var deltas = new CheckCampaign.Deltas(home);
        var rules = Vars.state.rules;
        rules.waves = rules.attackMode = rules.canGameOver = false;
        var core = CheckCoreStorage.put(20, 20, Vars.content.block(339), Team.sharded);
        var parts = new Building[6];
        int[] blocks = {412, 258, 412, 272, 412, item.id == 0 ? 325 : 181};
        for (int i : orders[order]) {
            var tile = Vars.world.tile(sites[i][0], sites[i][1]);
            tile.setBlock(Vars.content.block(blocks[i]), Team.sharded, i == 3 ? 3 : 0);
            parts[i] = tile.build;
        }
        int cap = Team.sharded.core().storageCapacity;
        equal("capacity", in.readInt(), cap);
        core.items.set(item, cap - 1);
        for (tick = 1; tick <= 600; tick++) {
            ((ItemSourceBuild)parts[0]).outputItem = tick < 115 || tick > 255 ? item : null;
            ((ItemSourceBuild)parts[2]).outputItem = item;
            ((ItemSourceBuild)parts[4]).outputItem = tick % 59 < 17 ? item : null;
            if (item.id == 3) parts[5].items.set(Vars.content.item(5), 8);
            rules.coreIncinerates = tick >= 171 && tick <= 260;
            if (tick == 351) core.items.set(item, cap - 120);
            else if (tick == 473) core.items.set(item, cap);
            else if (tick % 13 == 0) core.items.remove(item, 1);
            Vars.state.updateId++;
            home.info.update();
            Time.time = tick;
            Time.setInternalTime(tick);
            Groups.build.update();
            equal("stock", in.readInt(), core.items.get(item));
            equal("received", in.readInt(), Vars.state.stats.coreItemCount.get(item));
            equal("balance", in.readInt(), deltas.core(item));
            equal("raw", in.readInt(), deltas.produced(item));
            for (int i : new int[]{1,3,5})
                equal(parts[i].block.name, in.readInt(), parts[i].items.get(item));
            if (tick % 120 == 0) {
                for (var part : parts) {
                    try { CheckDucts.check(in, part, tick); }
                    catch (AssertionError error) { mismatch("sync " + part.block.name, error.getMessage()); }
                    bodies++;
                }
                var info = home.info;
                for (var map : List.of(info.production, info.rawProduction, info.export, info.imports)) {
                    float expected = in.readFloat(), actual = map.containsKey(item) ? map.get(item).mean : 0f;
                    if (Float.compare(expected, actual) != 0)
                        mismatch("rate", "Rust=" + expected + " JAR=" + actual);
                }
            }
            ticks++;
        }
        arrivals += Vars.state.stats.coreItemCount.get(item);
        home.info.prepare(home);
        rules.sector = CheckShipping.west;
        equal("depart", in.readInt(), home.items().get(item));
        cases++;
    }

    public static void main(String[] args) throws Exception {
        var dir = Path.of(args[0]);
        // Drill.canMine compares the block layer to CacheLayer.walls.
        mindustry.graphics.CacheLayer.init();
        CheckRoundState.init(dir);
        Core.settings.setJson(JsonIO.json);
        CheckShipping.legacy = true;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("core-contention.bin"))))) {
            while (in.available() > 0) trace(in);
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK core contention build=" + Version.buildString() + " cases=" + cases
            + " ticks=" + ticks + " bodies=" + bodies + " arrivals=" + arrivals);
    }
}
