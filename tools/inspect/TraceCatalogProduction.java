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

    private record Sample(Map<Integer, Machine> machines, Map<String, Integer> units) {
        static Sample read() {
            var machines = new TreeMap<Integer, Machine>();
            var units = new TreeMap<String, Integer>();
            for (var t : Vars.world.tiles) {
                if (t.isCenter() && t.build instanceof UnitBuild b) machines.put(t.pos(), Machine.read(b));
            }
            for (var u : Groups.unit) {
                var key = u.team.id + "\t" + u.type.name + "\t" + u.controller().getClass().getSimpleName();
                units.merge(key, 1, Integer::sum);
            }
            return new Sample(machines, units);
        }

        void write(String source, BufferedWriter plants, BufferedWriter survivors) throws IOException {
            for (var e : machines.entrySet()) {
                int pos = e.getKey();
                plants.write(source + "\t" + (pos >> 16) + "\t" + (short)pos + "\t" + e.getValue().fields() + "\n");
            }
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
             var survivors = Files.newBufferedWriter(out.resolve("survivors.tsv"))) {
            plants.write("map\tsource\tx\ty\tblock\tteam\tplan\tprogress\tpayload\tpayX\tpayY\tscale\tefficiency\tenabled\titems\tliquids\n");
            survivors.write("map\tsource\tteam\ttype\tcontroller\tcount\n");
            // Loading a Rust save also resets the JAR's world, timers and RNG.
            // Finish every independent map replay before loading the first one.
            for (var entry : samples.entrySet()) {
                int i = entry.getKey();
                Vars.player = Player.create();
                CheckWorldSave.load(root.resolve(i + ".live"));
                var jar = entry.getValue();
                var oxide = Sample.read();
                jar.write(paths.get(i) + "\tjar", plants, survivors);
                oxide.write(paths.get(i) + "\toxide", plants, survivors);
                var positions = new TreeSet<>(jar.machines.keySet());
                positions.addAll(oxide.machines.keySet());
                for (int pos : positions) {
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
