import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.world.Block;

/** Check liquid admissions independently of transfer pressure, then follow
 * the outlets of multi-cell tanks through normal building updates. */
public final class CheckLiquidRouting {
    static int inputs, layouts, ticks, snapshots, errors;
    static String where;

    static void check(String field, float rust, float official) {
        if (Float.floatToIntBits(rust) != Float.floatToIntBits(official)) {
            if (errors++ < 22) System.err.println(where + " " + field + " Rust=" + rust + " JAR=" + official);
        }
    }

    static DataInputStream records(Path file) throws IOException {
        return new DataInputStream(new BufferedInputStream(Files.newInputStream(file)));
    }

    static Building place(int position, Block block, int rotation, int team) {
        var tile = Vars.world.tile(position);
        tile.setBlock(block, Team.get(team), rotation);
        return tile.build;
    }

    static void admissions(Path dir) throws Exception {
        try (var in = records(dir.resolve("tank-inputs.bin"))) {
            for (var block : Vars.content.blocks()) {
                if (!block.hasLiquids) continue;
                where = block.name;
                check("id", in.readShort(), block.id);
                check("capacity", in.readFloat(), block.liquidCapacity);
                var sender = place((17 - (block.size - 1) / 2) << 16 | 18, Blocks.conduit, 0, 1);
                var dest = place(18 << 16 | 18, block, 0, 1);
                for (int setup = 0; setup < 4; setup++) {
                    dest.enabled = setup != 1;
                    for (var liquid : Vars.content.liquids()) {
                        where = block.name + " setup=" + setup + " input=" + liquid.name;
                        dest.liquids.clear();
                        dest.liquids.set(Liquids.water, setup == 2 ? 0.25f : setup == 3 ? 0.125f : 0f);
                        boolean accepted = dest.acceptLiquid(sender, liquid);
                        if (accepted) dest.handleLiquid(sender, liquid, 1.25f);
                        check("accepted", in.readFloat(), accepted ? 1.25f : 0);
                        check("water", in.readFloat(), dest.liquids.get(Liquids.water));
                        check("input", in.readFloat(), dest.liquids.get(liquid));
                        inputs++;
                    }
                }
                dest.tile.setAir();
                sender.tile.setAir();
            }
            if (in.read() != -1) throw new AssertionError("trailing admissions");
        }
    }

    static void outlets(Path dir) throws Exception {
        try (var in = records(dir.resolve("tank-outlets.bin"))) {
            while (in.available() > 0) {
                CheckShipping.init();
                Vars.state.rules.sector = null;
                Vars.world.setGenerating(false);
                Block block = Vars.content.block(in.readShort());
                var liquid = Vars.content.liquid(in.readShort());
                var production = liquid == Liquids.water ? null : new TraceProduction();
                int mode = in.readUnsignedByte(), count = in.readUnsignedByte();
                var source = place(18 << 16 | 18, block, 0, 1);
                var sinks = new ArrayList<Building>();
                var junctions = new ArrayList<Building>();
                for (int i = 0; i < count; i++) {
                    int start = in.readInt(), step = in.readInt();
                    int team = in.readUnsignedByte(), hops = in.readUnsignedByte();
                    for (int j = 0; j < hops; j++) {
                        var type = Vars.content.block((i + j) % 2 == 0 ? 292 : 297);
                        junctions.add(place(start + step*j, type, 0, 1));
                    }
                    var sink = place(start + step*hops, Blocks.liquidRouter, 0, team);
                    sink.enabled = false;
                    sinks.add(sink);
                }
                for (int tick = 1; tick <= 480; tick++) {
                    where = block.name + " layout=" + mode + " t=" + tick;
                    Time.time = tick;
                    Time.setInternalTime(tick);
                    source.enabled = in.readBoolean();
                    boolean open = in.readBoolean();
                    for (var bridge : junctions) bridge.enabled = open;
                    source.liquids.set(liquid, in.readFloat());
                    for (var sink : sinks) sink.liquids.set(liquid, in.readFloat());
                    source.update();
                    float remaining = source.liquids.get(liquid);
                    check("source", in.readFloat(), remaining);
                    for (var sink : sinks) {
                        sink.update();
                        check("outlet " + sink.pos(), in.readFloat(), sink.liquids.get(liquid));
                    }
                    if (tick % 120 == 0) {
                        var buf = new DataInputStream(new ByteArrayInputStream(in.readNBytes(in.readUnsignedShort())));
                        source.readSync(Reads.get(buf), source.version());
                        check("unread", buf.available(), 0);
                        check("sync", source.liquids.get(liquid), remaining);
                        snapshots++;
                    }
                    if (production != null) production.compare(in, where);
                    ticks++;
                }
                layouts++;
            }
        }
    }

    public static void main(String[] args) throws Exception {
        var folder = Path.of(args[0]);
        CheckRoundState.init(folder);
        CheckShipping.init();
        Vars.state.rules.sector = null;
        admissions(folder);
        outlets(folder);
        TraceProduction.report();
        if (errors != 0) throw new AssertionError(errors + " liquid mismatches");
        System.out.println("OK liquid routing build=" + Version.buildString() + " inputs=" + inputs
            + " layouts=" + layouts + " ticks=" + ticks + " snapshots=" + snapshots);
    }
}
