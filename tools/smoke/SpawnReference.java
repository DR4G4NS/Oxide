import java.lang.reflect.Field;
import java.nio.ByteBuffer;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import mindustry.gen.EntitySnapshotCallPacket;
import mindustry.gen.PlayerSpawnCallPacket;

/** Single-spawn clients without a loaded world cannot resolve the
 * Player through Groups. Match the owner in the reliable join snapshot
 * to the preceding spawn call, including in a room with multiple players.
 */
final class SpawnReference {
    private final CountDownLatch ready = new CountDownLatch(1);
    private volatile int unit = -1;
    private int player = -1;

    private static ByteBuffer fields(Object packet) {
        try {
            Field data = packet.getClass().getDeclaredField("DATA");
            data.setAccessible(true);
            return ByteBuffer.wrap((byte[])data.get(packet));
        } catch (ReflectiveOperationException e) {
            throw new AssertionError("missing packet fields", e);
        }
    }

    boolean observe(Object packet) {
        if (unit != -1) return false;
        if (packet instanceof PlayerSpawnCallPacket) {
            // Packed tile, then Player reference.
            player = fields(packet).getInt(4);
        } else if (player != -1 && packet instanceof EntitySnapshotCallPacket) {
            ByteBuffer in = fields(packet);
            if (in.getShort() != 2 || in.getShort() != in.remaining() || in.remaining() < 19)
                return false;
            int id = in.getInt();
            in.get(); // unit class
            if (in.get() != 0) return false; // core ships have no abilities
            in.getFloat();
            in.getFloat();
            if (in.get() != 0 || in.getInt() != player) return false;
            unit = id;
            ready.countDown();
            return true;
        }
        return false;
    }

    // The legacy smoke has no NetClient world. Inspect the first core
    // unit up through TypeIO.writeMounts, matching both owner and target.
    boolean firingAt(EntitySnapshotCallPacket packet, float x, float y) {
        if (unit == -1) return false;
        ByteBuffer in = fields(packet);
        if (in.getShort() < 1 || in.getShort() != in.remaining() || in.remaining() < 41
                || in.getInt() != unit) return false;
        in.get(); // class
        if (in.get() != 0 || in.getFloat() != x || in.getFloat() != y
                || in.get() != 0 || in.getInt() != player) return false;
        in.getFloat(); // elevation
        in.getLong(); // flag
        if (in.getFloat() <= 0f || in.get() == 0) return false;
        in.getInt(); // mining position
        int count = in.get() & 255;
        for (int i = 0; i < count; i++) {
            int flags = in.get();
            float aimX = in.getFloat(), aimY = in.getFloat();
            if ((flags & 1) != 0 && aimX == x && aimY == y) return true;
        }
        return false;
    }

    boolean deliveredCopper(mindustry.gen.TransferItemToCallPacket packet) {
        ByteBuffer in = fields(packet);
        return in.remaining() == 23 && in.get() == 2 && in.getInt() == unit
            && in.getShort() == 0 && in.getInt() == 1
            && Math.abs(in.getFloat() - 280f) <= 4f && Math.abs(in.getFloat() - 800f) <= 4f
            && in.getInt() == ((40 << 16) | 100);
    }

    int id() {
        if (unit == -1) throw new AssertionError("missing avatar for player " + player);
        return unit;
    }

    void await() throws InterruptedException {
        if (!ready.await(10, TimeUnit.SECONDS)) throw new AssertionError("missing join snapshot");
    }
}
