import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.gen.Groups;
import mindustry.gen.Player;
import mindustry.world.blocks.defense.MendProjector;
import mindustry.world.blocks.defense.OverdriveProjector;
import mindustry.world.blocks.units.UnitBlock.UnitBuild;
import mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild;

/** Optional observations at tick 420. Preserve both sides even when identities or random phases differ. */
final class TraceCatalogProduction {
    // Collect inputs to ObjectSet without exporting the proximity order.
    // A sorted position key is stable across the original and replay worlds.
    static byte[] identities(String name) throws IOException {
        var rows = new TreeMap<Integer, Integer>();
        for (var tile : Vars.world.tiles) {
            if (tile.isCenter() && tile.build != null) {
                rows.put(tile.pos(), System.identityHashCode(tile.build));
            }
        }
        var bytes = new ByteArrayOutputStream();
        try (var data = new DataOutputStream(bytes)) {
            data.writeUTF(mindustry.core.Version.buildString());
            data.writeUTF(name);
            data.writeInt(rows.size());
            for (var row : rows.entrySet()) {
                data.writeInt(row.getKey());
                data.writeInt(row.getValue());
            }
        }
        return bytes.toByteArray();
    }

    static int contacts(Path file, Path out, String name) throws IOException {
        var actual = identities(name);
        boolean replay = Files.exists(file);
        if (replay && !Arrays.equals(actual, Files.readAllBytes(file))) {
            throw new AssertionError("different initial building identities on " + name);
        }
        if (out != null) {
            Files.createDirectories(out.getParent());
            Files.write(out, actual);
        }
        return replay ? 1 : 0;
    }

    static int matchCharges(Path file, long seed) throws IOException {
        var expected = new TreeMap<Integer, Float>();
        for (var tile : Vars.world.tiles) {
            if (!tile.isCenter()) continue;
            if (tile.build instanceof MendProjector.MendBuild mend) {
                float reload = ((MendProjector)mend.block).reload;
                mend.charge = new arc.math.Rand((seed << 32) | Integer.toUnsignedLong(tile.pos())).nextFloat() * reload;
                expected.put(tile.pos(), mend.charge);
            } else if (tile.build instanceof OverdriveProjector.OverdriveBuild boost) {
                float reload = ((OverdriveProjector)boost.block).reload;
                boost.charge = new arc.math.Rand((seed << 32) | Integer.toUnsignedLong(tile.pos())).nextFloat() * reload;
                expected.put(tile.pos(), boost.charge);
            }
        }
        try (var data = new DataInputStream(Files.newInputStream(file))) {
            int size = data.readInt();
            if (size != expected.size()) throw new AssertionError("projectors " + size + " != " + expected.size());
            for (var e : expected.entrySet()) {
                if (data.readInt() != e.getKey() || data.readFloat() != e.getValue())
                    throw new AssertionError("initial charge at " + e.getKey());
            }
            if (data.read() != -1) throw new AssertionError("trailing projector data");
            return size;
        }
    }

    private record Machine(int block, int team, int plan, float progress, int payload, float x, float y,
                           float scale, float efficiency, boolean enabled, String items, String liquids) {
        static Machine read(UnitBuild b) {
            var items = new StringJoiner(",");
            if (b.items != null) for (var item : Vars.content.items()) {
                int count = b.items.get(item);
                if (count != 0) items.add(item.id + "=" + count);
            }
            var liquids = new StringJoiner(",");
            if (b.liquids != null) for (var liquid : Vars.content.liquids()) {
                float amount = b.liquids.get(liquid);
                if (amount != 0) liquids.add(liquid.id + "=" + amount);
            }
            return new Machine(b.block.id, b.team.id, b instanceof UnitFactoryBuild f ? f.currentPlan : -1,
                b.progress, b.payload == null ? -1 : b.payload.unit.type.id, b.payVector.x, b.payVector.y,
                b.timeScale(), b.efficiency, b.enabled, items.toString(), liquids.toString());
        }

        String fields() {
            return block + "\t" + team + "\t" + plan + "\t" + progress + "\t" + payload + "\t"
                + x + "\t" + y + "\t" + scale + "\t" + efficiency + "\t" + enabled + "\t" + items + "\t" + liquids;
        }
    }

    private record Sample(Map<Integer, Machine> machines, Map<String, Integer> units, List<String> bodies) {
        static Sample read() {
            var machines = new TreeMap<Integer, Machine>();
            var units = new TreeMap<String, Integer>();
            var bodies = new ArrayList<String>();
            for (var t : Vars.world.tiles) {
                if (t.isCenter() && t.build instanceof UnitBuild b) machines.put(t.pos(), Machine.read(b));
            }
            for (var u : Groups.unit) {
                // A falling unit is still in Groups.unit. SaveIO restores its health
                // and elevation, but the transient dead flag can be clear on read.
                var control = u.controller();
                var key = u.team.id + "\t" + u.type.name + "\t" + control.getClass().getSimpleName()
                    + "\t" + (u.health <= 0f ? "nonpositive" : "positive");
                units.merge(key, 1, Integer::sum);
                int processor = control instanceof mindustry.ai.types.LogicAI logic && logic.controller != null
                    ? logic.controller.pos() : -1;
                bodies.add(key + "\t" + u.id + "\t" + u.x + "\t" + u.y + "\t" + u.vel.x + "\t" + u.vel.y
                    + "\t" + u.elevation + "\t" + u.health + "\t" + u.shield + "\t" + u.flag + "\t" + processor
                    + "\t" + (u.stack.item == null ? -1 : u.stack.item.id) + "\t" + u.stack.amount);
            }
            return new Sample(machines, units, bodies);
        }

        void write(String source, BufferedWriter plants, BufferedWriter survivors, BufferedWriter positions) throws IOException {
            for (var e : machines.entrySet()) {
                int pos = e.getKey();
                plants.write(source + "\t" + (pos >> 16) + "\t" + (short)pos + "\t" + e.getValue().fields() + "\n");
            }
            for (var line : bodies) positions.write(source + "\t" + line + "\n");
            for (var e : units.entrySet()) survivors.write(source + "\t" + e.getKey() + "\t" + e.getValue() + "\n");
        }
    }

    private final Map<Integer, Sample> samples = new TreeMap<>();

    void observe(int index) {
        samples.put(index, Sample.read());
    }

    void write(Path out, Path root, List<String> paths) throws Exception {
        Files.createDirectories(out);
        int total = 0, absent = 0, progress = 0, cargo = 0, population = 0;
        try (var plants = Files.newBufferedWriter(out.resolve("production.tsv"));
             var positions = Files.newBufferedWriter(out.resolve("positions.tsv"));
             var survivors = Files.newBufferedWriter(out.resolve("survivors.tsv"))) {
            plants.write("map\tsource\tx\ty\tblock\tteam\tplan\tprogress\tpayload\tpayX\tpayY\tscale\tefficiency\tenabled\titems\tliquids\n");
            var unitKey = "map\tsource\tteam\ttype\tcontroller\thealthSign\t";
            survivors.write(unitKey + "count\n");
            positions.write(unitKey + "id\tx\ty\tvx\tvy\televation\thealth\tshield\tflag\tprocessor\titem\tamount\n");
            // Loading a Rust save also resets the JAR's world, timers and RNG.
            // Finish every independent map replay before loading the first one.
            for (var entry : samples.entrySet()) {
                int i = entry.getKey();
                Vars.player = Player.create();
                CheckWorldSave.load(root.resolve(i + ".live"));
                var jar = entry.getValue();
                var oxide = Sample.read();
                jar.write(paths.get(i) + "\tjar", plants, survivors, positions);
                oxide.write(paths.get(i) + "\toxide", plants, survivors, positions);
                var sites = new TreeSet<>(jar.machines.keySet());
                sites.addAll(oxide.machines.keySet());
                for (int pos : sites) {
                    Machine a = jar.machines.get(pos), b = oxide.machines.get(pos);
                    if (a == null || b == null || a.block != b.block || a.team != b.team) {
                        absent++;
                        continue;
                    }
                    total++;
                    if (!(Math.abs(a.progress - b.progress) <= 0.002f)) progress++;
                    if (a.payload != b.payload) cargo++;
                }
                if (!jar.units.equals(oxide.units)) population++;
            }
        }
        System.out.println("Observed production sites=" + total + " unmatched=" + absent
            + " progressDifferences=" + progress + " payloadDifferences=" + cargo
            + " survivorMapsDifferent=" + population + " output=" + out);
    }
}
