import arc.util.io.Reads;
import java.io.ByteArrayInputStream;
import java.io.DataInputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.atomic.AtomicIntegerArray;
import java.util.concurrent.atomic.LongAdder;
import mindustry.gen.*;

/** A single observer reads all assignments and measures the returned positions. */
final class BenchFlight {
    private static final double radius = 48, radiansPerSecond = Math.PI / 4;
    private final AtomicIntegerArray ships;
    private final Map<Integer, Integer> owners = new HashMap<>();
    private final int[] quadrants;
    private final LongAdder corrections = new LongAdder();
    private long samples;
    private double squaredError;

    BenchFlight(int players) {
        ships = new AtomicIntegerArray(players);
        quadrants = new int[players];
        for (int i = 0; i < players; i++) ships.set(i, -1);
    }

    private double phase(int index, double elapsed) {
        return elapsed * radiansPerSecond + 2 * Math.PI * index / ships.length();
    }

    void move(ClientSnapshotCallPacket input, int index, int step, boolean measured) {
        double seconds = step / (double)BenchLoadN.hz;
        double a = phase(index, seconds - (measured ? 0 : BenchLoadN.warmup));
        double r = radius * (measured ? 1 : Math.min(seconds, 1));
        input.unitID = ships.get(index);
        input.x = input.viewX = BenchLoadN.x + (float)(r * Math.cos(a));
        input.y = input.viewY = BenchLoadN.y + (float)(r * Math.sin(a));
        input.pointerX = input.x;
        input.pointerY = input.y;
        input.rotation = input.baseRotation = (float)(((Math.toDegrees(a) + 90) % 360 + 360) % 360);
        input.xVelocity = (float)(-r * radiansPerSecond * Math.sin(a) / 60);
        input.yVelocity = (float)(r * radiansPerSecond * Math.cos(a) / 60);
    }

    void corrected() {
        corrections.increment();
    }

    // Only the first client calls this method. The sending thread reads
    // the assignment per name, independent of the order in Groups.sync.
    synchronized void observe(EntitySnapshotCallPacket packet, long now) throws IOException {
        BenchLoadN.decode(packet);
        var input = new DataInputStream(new ByteArrayInputStream(packet.data));
        var read = new Reads(input);
        var raw = ByteBuffer.wrap(packet.data);
        boolean measured = BenchLoadN.sample(now);
        for (int n = 0; n < packet.amount; n++) {
            int id = input.readInt(), kind = input.readUnsignedByte();
            var entity = (Syncc)EntityMapping.map(kind).get();
            entity.id(id);
            entity.readSync(read);
            entity.snapSync();
            if (entity instanceof Player p && p.name.startsWith("bench-")) {
                int index = Integer.parseInt(p.name.substring(6));
                // TypeIO resolves a unit by ID during readSync. A player may
                // precede its unit. Read the original reference before x,y.
                int offset = packet.data.length - input.available() - 13;
                if (raw.get(offset) != 2) continue;
                int ship = raw.getInt(offset + 1);
                int prior = ships.getAndSet(index, ship);
                if (ship == prior) continue;
                if (prior != -1) throw new IOException("changed hull for " + p.name);
                if (owners.put(ship, index) != null)
                    throw new IOException("shared hull " + ship);
            } else if (measured && entity instanceof Unit u && u.spawnedByCore) {
                Integer owner = owners.get(id);
                if (owner == null) continue;
                if (u.isShooting) throw new IOException("unexpected shooting on hull " + id);
                double dx = u.x - BenchLoadN.x, dy = u.y - BenchLoadN.y;
                double a = phase(owner, (now - BenchLoadN.from) * 1e-9);
                double ex = dx - radius * Math.cos(a), ey = dy - radius * Math.sin(a);
                squaredError += ex * ex + ey * ey;
                samples++;
                // Require movement on the observed ship, not just transmitted inputs.
                if (dx * dx + dy * dy > radius * radius / 4)
                    quadrants[owner] |= 1 << ((dx > 0 ? 1 : 0) | (dy > 0 ? 2 : 0));
            }
        }
        if (input.available() != 0) throw new IOException("trailing entity data");
    }

    synchronized void report() {
        int complete = 0;
        for (int mask : quadrants) if (mask == 15) complete++;
        System.out.printf(java.util.Locale.ROOT, "FLIGHT %d %d %d %d %.6f%n",
            owners.size(), complete, samples, corrections.sum(), Math.sqrt(squaredError / samples));
    }
}
