import arc.Core;
import arc.files.Fi;
import arc.math.Mathf;
import java.io.*;
import java.nio.file.*;
import java.util.zip.GZIPInputStream;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.io.MapIO;
import mindustry.io.SaveIO;

/** Replay the fresh map loader at a specified random state, before play starts. */
public final class CheckFilters {
    static int cases, filters, errors, changes, checks, climates, events;
    static long cells, stock;
    static void check(Path root, String[] row) throws Exception {
        var file = new Fi(root.resolve(row[0] + ".msav").toFile());
        var map = MapIO.createMap(file, false);
        if (!row[6].isEmpty()) map.tags.put("genfilters", row[6]);
        var count = map.filters().size;
        if (count != Integer.parseInt(row[3])) {
            System.err.println(row[1] + " filters " + count + " vs " + row[3]);
            errors++;
        }
        filters += count;
        var context = Vars.world.new FilterContext(map) {
            @Override public void applyFilters() {
                var tiles = Vars.world.tiles;
                long[] before = new long[tiles.width * tiles.height];
                for (var t : tiles) before[t.array()] = CheckCatalog.terrain(t);
                Mathf.rand.setSeed(Long.parseLong(row[2]));
                super.applyFilters();
                for (int i = 0; i < 2; i++) {
                    if (Mathf.rand.getState(i) != Long.parseLong(row[4 + i])) {
                        errors++;
                        System.err.println(row[1] + " random word " + i + " " + Mathf.rand.getState(i) + " vs " + row[4 + i]);
                    }
                }
                try (var data = new DataInputStream(new BufferedInputStream(new GZIPInputStream(
                        Files.newInputStream(root.resolve(cases + ".terrain.gz")))))) {
                    int mismatch = 0;
                    for (var t : tiles) {
                        cells++;
                        if (row[6].isEmpty()) stock++;
                        if (before[t.array()] != CheckCatalog.terrain(t)) changes++;
                        int floor = data.readShort(), overlay = data.readShort(), block = data.readShort();
                        byte flags = data.readByte(), ground = data.readByte(), ore = data.readByte();
                        int extra = data.readInt();
                        if (t.floorID() != floor || t.overlayID() != overlay || t.blockID() != block
                                || t.data != flags || t.floorData != ground || t.overlayData != ore || t.extraData != extra) {
                            if (mismatch++ == 0) {
                                System.err.printf("%s (%d,%d) JAR %d/%d/%d %d,%d,%d,%d vs Rust %d/%d/%d %d,%d,%d,%d%n",
                                    row[1], t.x,t.y, t.floorID(),t.overlayID(),t.blockID(),t.data,t.floorData,t.overlayData,t.extraData,
                                    floor,overlay,block,flags,ground,ore,extra);
                            }
                        }
                    }
                    if (data.read() != -1) throw new AssertionError("trailing tiles");
                    if (mismatch > 0) {
                        System.err.println(row[1] + " mismatches " + mismatch);
                        errors += mismatch;
                    }
                    checks++;
                } catch (IOException e) {
                    throw new UncheckedIOException(e);
                }
            }
        };
        SaveIO.load(file, context);
        var trace=root.resolve(row[0]+".climate");
        if (row[6].isEmpty() && Files.exists(trace)) {
            var rust=mindustry.io.JsonIO.read(mindustry.game.Rules.class,Files.readString(trace));
            var previous=Vars.state.rules.sector;
            var part=Vars.state.rules.sector=rust.sector;
            Mathf.rand.setSeed(Long.parseLong(row[2]));
            part.planet.generator.addWeather(part, Vars.state.rules);
            String generated=mindustry.io.JsonIO.write(Vars.state.rules.weather);
            String imported=mindustry.io.JsonIO.write(rust.weather);
            if(!generated.equals(imported)){
                System.err.println(row[1]+" weather JAR "+generated+" Rust "+imported);
                errors++;
            }
            events+=rust.weather.size;
            climates++;
            Vars.state.rules.sector=previous;
        }
        cases++;
    }

    public static void main(String[] args) throws Exception {
        var root = Path.of(args[0]);
        Version.init();
        Core.files = new arc.mock.MockFiles();
        mindustry.graphics.CacheLayer.init();
        CheckWorldSave.setup(root);
        Vars.mods = new mindustry.mod.Mods();
        Vars.netClient = new mindustry.core.NetClient();
        for (String line : Files.readAllLines(root.resolve("filters.tsv"))) check(root, line.split("\t", -1));
        System.out.printf("OK filters build=%s cases=%d stock=%d tiles=%d filters=%d changed=%d climates=%d events=%d%n",
            Version.buildString(),cases,stock,cells,filters,changes,climates,events);
        if (checks != 118 || climates != 95 || cases != checks || stock != 19586152 || filters < 1000 || changes < 10000 || errors != 0)
            throw new AssertionError("terrain mismatches " + errors);
    }
}
