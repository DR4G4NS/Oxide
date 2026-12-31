import arc.util.Time;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.world.Block;
import mindustry.world.Tile;
import mindustry.world.blocks.distribution.Router.RouterBuild;

/** Observe actual JVM object hashes independently of the resulting order.
 * Rust uses only the hashes as input, then checks every port and transfer. */
public final class CheckProximity {
    static RouterBuild place(int id, int dx, int dy) {
        var tile = Vars.world.tile(16 + dx, 16 + dy);
        tile.setBlock(Vars.content.block(id), Team.sharded);
        return (RouterBuild)tile.build;
    }

    static final int[][] layouts = {{1,0,2,3}, {2,3,1,0}, {0,3,1,2}, {3,2,1,0}};

    /** Build the source before, between or after the two pairs of neighbours. */
    record Outlets(Building source, Building[] ports) {
        void write(DataOutputStream out, int resource) throws IOException {
            out.writeShort(resource);
            for (var p : ports) out.writeInt(System.identityHashCode(p));
            order(out, source, ports);
        }
    }

    static Outlets arrange(Block block, Block receiver, int variant, int floor, int overlay) {
        Vars.world.resize(32, 32).fill();
        int low = 16 - (block.size - 1) / 2, high = 16 + block.size / 2;
        for (int x = low; x <= high; x++) {
            for (int y = low; y <= high; y++) {
                Vars.world.tiles.set(x, y, new Tile(x, y, floor, overlay, 0));
            }
        }
        Time.delta = 1f;
        Time.time = 0f;
        Time.setInternalTime(0f);
        int[][] coords = {{high+1,16}, {16,high+1}, {low-1,16}, {16,low-1}};
        var ports = new Building[4];
        var tile = Vars.world.tile(16,16);
        for (int i = 0; i <= 4; i++) {
            if (i == Math.min(4, 2 * variant)) tile.setBlock(block, Team.sharded, 0);
            if (i < 4) {
                int j = layouts[variant][i];
                var p = Vars.world.tile(coords[j][0], coords[j][1]);
                p.setBlock(block.id == 259 && j == 2 ? block : receiver, Team.sharded, 0);
                ports[j] = p.build;
            }
        }
        return new Outlets(tile.build, ports);
    }

    static byte[] body(mindustry.gen.Building router, boolean save) {
        var data = new ByteArrayOutputStream();
        var writer = Writes.get(new DataOutputStream(data));
        if (save) router.writeAll(writer);
        else router.writeSync(writer);
        return data.toByteArray();
    }

    static void order(DataOutputStream out, mindustry.gen.Building router, mindustry.gen.Building[] ports) throws IOException {
        if (router.proximity.size != ports.length) throw new AssertionError("incomplete proximity");
        for (var peer : router.proximity) {
            int i = Arrays.asList(ports).indexOf(peer);
            if (i < 0) throw new AssertionError("unknown peer");
            out.writeByte(i);
        }
    }

    static void run(DataInputStream in, DataOutputStream out) throws IOException {
        int id = in.readShort(), before = in.readUnsignedByte();
        int[][] offsets = id == 266 ? CheckRouting.small : CheckRouting.large;
        int n = offsets.length;
        int[] next = new int[n];
        for (int i = 0; i < n; i++) next[i] = in.readUnsignedByte();
        var ports = new RouterBuild[n];
        RouterBuild center = null;
        for (int phase = 0; phase < 2; phase++) {
            if (phase == 1 && id == 267) center.rotation = 4 + next[0] % 4;
            int cursor = phase == 1 ? center.rotation : -1;
            byte[] saved = phase == 0 ? null : body(center, true);
            Vars.world.resize(32, 32).fill();
            if (saved != null) Vars.world.beginMapLoad();
            for (int i = 0; i <= n; i++) {
                if (i == before) center = place(id, 0, 0);
                if (i < n) {
                    int p = next[i];
                    ports[p] = place(266, offsets[p][0], offsets[p][1]);
                }
            }
            if (saved != null) {
                var input = new DataInputStream(new ByteArrayInputStream(saved));
                center.readAll(Reads.get(input), center.version());
                if (input.read() != -1) throw new AssertionError("trailing save");
                Vars.world.endMapLoad();
                if (center.rotation != cursor) throw new AssertionError("lost cursor "+cursor);
            }
            for (var p : ports) out.writeInt(System.identityHashCode(p));
            order(out, center, ports);
            for (int step = 1; step <= 480; step++) {
                Time.time = 240 + phase * 480 + step;
                Time.setInternalTime(Time.time);
                if (step == 129 || step == 287) {
                    mindustry.input.InputHandler.rotateBlock(null, center, step == 129);
                    order(out, center, ports);
                }
                if (step == 160) {
                    int i = next[0];
                    ports[i].tile.setAir();
                    ports[i] = place(266, offsets[i][0], offsets[i][1]);
                    out.writeInt(System.identityHashCode(ports[i]));
                    order(out, center, ports);
                }
                int open = in.readUnsignedByte();
                var item = Vars.content.item(in.readUnsignedByte());
                for (int i = 0; i < n; i++) {
                    var p = ports[i];
                    if (p.items.any()) p.removeStack(p.items.first(), 1);
                    if ((open & 1 << i) == 0) p.handleItem(center, Vars.content.item(20));
                }
                if (center.acceptItem(ports[0], item)) center.handleItem(ports[0], item);
                center.update();
                int chosen = 255;
                for (int i = 0; i < n; i++) {
                    if (ports[i].items.any() && ports[i].items.first().id < 3) {
                        if (chosen != 255) throw new AssertionError("duplicated item");
                        chosen = i;
                    }
                }
                out.writeByte(chosen);
                if (step % 120 == 0) {
                    byte[] data = body(center, false);
                    out.writeInt(data.length);
                    out.write(data);
                }
            }
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Vars.world.setGenerating(false);
        int edges = 0;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0], "proximity.bin"))));
             var out = new DataOutputStream(new BufferedOutputStream(Files.newOutputStream(Path.of(args[0], "ports.bin"))))) {
            for (int i = 0; i < 12; i++) run(in, out);
            for (var block : Vars.content.blocks()) {
                if (in.readUnsignedByte() != block.size) throw new AssertionError("size " + block);
                for (var offset : mindustry.world.Edges.getEdges(block.size)) {
                    int x = in.readByte(), y = in.readByte();
                    if (x != offset.x || y != offset.y) {
                        throw new AssertionError(block + " edge " + edges + " " + x + "," + y + " vs " + offset);
                    }
                    edges++;
                }
            }
            if (in.read() != -1) throw new AssertionError("trailing schedule");
        }
        System.out.println("OK proximity build=" + Version.buildString()
            + " placements=12 reloads=12 replacements=24 rotations=48 ticks=11520 snapshots=96"
            + " blocks=" + Vars.content.blocks().size + " edges=" + edges + TraceCraftPorts.record(Path.of(args[0]))
            + TraceBridgePorts.record(Path.of(args[0]))
            + TraceFluidPorts.record(Path.of(args[0]))
            + TraceItemPorts.record(Path.of(args[0])));
    }
}
