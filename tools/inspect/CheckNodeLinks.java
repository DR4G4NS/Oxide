import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.io.TypeIO;
import mindustry.world.Block;
import mindustry.world.Tile;
import mindustry.world.blocks.power.PowerNode;

/** Use the initialized validator on isolated hitboxes, then replay the same
 * config objects on a real grid including the opposite end of each link. */
public final class CheckNodeLinks {
    static int reach, accepted, actions, links, reverse;
    static final Map<String, Integer> errors = new TreeMap<>();

    static class Site extends Tile {
        Site(int x, int y, Block type) {
            super(x, y);
            block = type;
            build = type.newBuilding().create(type, Team.sharded);
            build.tile = this;
            build.set(drawx(), drawy());
        }
    }

    static void check(boolean ok, String field, String where) {
        if (!ok && errors.merge(field, 1, Integer::sum) <= 4)
            System.err.println(field + " " + where);
    }

    static void geometry(DataInputStream in, PowerNode node) throws IOException {
        Building source = new Site(64, 64, node).build;
        int samples = in.readUnsignedShort();
        for (int i = 0; i < samples; i++) {
            int pos = in.readInt(), x = pos >> 16, y = (short)pos;
            for (Block type : Vars.content.blocks()) {
                if (!type.hasPower) continue;
                Building target = new Site(x, y, type).build;
                boolean valid = node.linkValid(source, target);
                if (valid) accepted++;
                check(in.readBoolean() == valid, "range",
                    node + " -> " + type + " @ " + x + "," + y + " official=" + valid);
                reach++;
            }
        }
    }

    static Building place(int pos, Block block) {
        var tile = Vars.world.tile(pos);
        tile.setBlock(block, Team.sharded, 0);
        return tile.build;
    }

    static void configure(DataInputStream in, PowerNode node) throws IOException {
        if (in.readShort() != node.id) throw new AssertionError("node " + node);
        var other = Vars.content.block(in.readShort());
        int count = in.readUnsignedByte();
        if (count != node.maxNodes + 2) throw new AssertionError(node + " maxNodes");
        var source = place(in.readInt(), node);
        var targets = new Building[count];
        for (int i = 0; i < count; i++) targets[i] = place(in.readInt(), other);
        int commands = in.readUnsignedByte();
        for (int i = 0; i < commands; i++) {
            String where = node + " step=" + i;
            var input = new DataInputStream(new ByteArrayInputStream(in.readNBytes(in.readUnsignedShort())));
            source.configured(null, TypeIO.readObject(Reads.get(input)));
            if (input.available() != 0) throw new AssertionError(where + " trailing object");
            var out = new ByteArrayOutputStream();
            TypeIO.writeObject(Writes.get(new DataOutputStream(out)), source.config());
            byte[] oxide = in.readNBytes(in.readUnsignedShort());
            check(Arrays.equals(oxide, out.toByteArray()), "config", where +
                " rust=" + HexFormat.of().formatHex(oxide) + " official=" + HexFormat.of().formatHex(out.toByteArray()));
            int n = in.readUnsignedByte();
            int[] positions = new int[n];
            for (int j = 0; j < n; j++) positions[j] = in.readInt();
            check(Arrays.equals(positions, source.power.links.toArray()), "snapshot", where +
                " rust=" + Arrays.toString(positions) + " official=" + source.power.links);
            links += source.power.links.size;
            for (var target : targets) {
                boolean linked = target.power.links.contains(source.pos());
                check(in.readBoolean() == linked, "reverse", where + " target=" + target.pos() + " official=" + linked);
                if (linked) reverse++;
            }
            actions++;
        }
        for (var target : targets) target.tile.setAir();
        source.tile.setAir();
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        var dir = Path.of(args[0]);
        CheckWorldSave.setup(dir);
        Vars.world.resize(128, 128).fill();
        Vars.world.setGenerating(true);
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("node-links.bin"))))) {
            for (Block block : Vars.content.blocks()) {
                if (!(block instanceof PowerNode node)) continue;
                if (in.readShort() != node.id) throw new AssertionError("unexpected node " + node);
                geometry(in, node);
                configure(in, node);
            }
            if (in.read() != -1) throw new AssertionError("trailing bytes");
        }
        String summary = "power links build=" + Version.buildString() +
            " reach=" + reach + " valid=" + accepted + " actions=" + actions + " links=" + links + " reverse=" + reverse;
        if (!errors.isEmpty()) throw new AssertionError(summary + " mismatches=" + errors);
        System.out.println("OK " + summary);
    }
}
