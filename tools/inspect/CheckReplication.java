import arc.util.io.Reads;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.gen.*;
import mindustry.net.*;

/** Check real admission order before comparing the serializer boundaries.
 * The serializer consumes the compressed TCP (and UDP, after the length) body. */
final class CheckReplication {
    record Size(int count, int bytes) {}
    static final List<Size> official = new ArrayList<>();
    static final ArcNetProvider.PacketSerializer codec = new ArcNetProvider.PacketSerializer();
    static final Net server = new Net(null) {
        public boolean active() { return true; }
        public boolean server() { return true; }
        public boolean client() { return false; }
        public void send(Object value, boolean reliable) {
            if (value instanceof EntitySnapshotCallPacket frame) {
                if (reliable) throw new AssertionError("reliable entity sync");
                official.add(new Size(frame.amount, frame.data.length));
            }
        }
    };

    static void check(Path directory) throws Exception {
        if (Administration.Config.snapshotInterval.num() != 200)
            throw new AssertionError("unexpected vanilla interval");
        Vars.state.rules.fog = false;
        Vars.netServer = new NetServer();
        var client = Vars.net;
        int actors = 0, snapshots = 0;
        try (var in = new DataInputStream(Files.newInputStream(directory.resolve("replication.bin")))) {
            for (int players : new int[]{1, 2, 5, 6, 7, 8, 16, 32, 64, 100}) {
                var expected = CheckSyncOrder.population(players);
                if (expected.size() != 2 * players) throw new AssertionError("lost players");
                int slot = 0;
                Groups.clear();
                Vars.net = client;
                List<Size> rust = new ArrayList<>();
                int observed = in.readInt(), packets = in.readInt();
                if (observed != players || packets < 2) throw new AssertionError("population " + observed);
                for (int i=0; i<packets; i++) {
                    var buffer = ByteBuffer.wrap(in.readNBytes(in.readUnsignedShort()));
                    var packet = (Packet)codec.read(buffer);
                    packet.handled();
                    if (buffer.hasRemaining()) throw new AssertionError("trailing ArcNet data");
                    if (i==0) {
                        if (!(packet instanceof StateSnapshotCallPacket)) throw new AssertionError(packet);
                        continue;
                    }
                    var entity = (EntitySnapshotCallPacket)packet;
                    rust.add(new Size(entity.amount, entity.data.length));
                    var input = new DataInputStream(new ByteArrayInputStream(entity.data));
                    for (int j=0; j<entity.amount; j++) {
                        int id = input.readInt();
                        if (expected.get(slot) != id)
                            throw new AssertionError(players + " players, slot " + slot +
                                " Rust=" + id + " Java=" + expected.get(slot));
                        slot++;
                        var actor = (Syncc)EntityMapping.map(input.readUnsignedByte()).get();
                        actor.id(id);
                        actor.readSync(Reads.get(input));
                        actor.snapSync();
                        if (Groups.sync.getByID(id) != null) throw new AssertionError("duplicate " + id);
                        if (actor instanceof Unit u) Groups.unit.add(u);
                        else if (actor instanceof Player p) Groups.player.add(p);
                        else throw new AssertionError("unexpected actor " + actor);
                        Groups.sync.add(actor);
                        actors++;
                    }
                    if (input.available()!=0) throw new AssertionError("trailing sync bytes");
                }
                if (Groups.player.size()!=players || Groups.unit.size()!=players)
                    throw new AssertionError("missing actors");
                official.clear();
                Vars.net = server;
                Vars.netServer.writeEntitySnapshotsAll();
                Vars.net = client;
                if (!rust.equals(official)) throw new AssertionError(players + " Rust=" + rust + " Java=" + official);
                snapshots += official.size();
            }
            if (in.read()!=-1) throw new AssertionError("trailing replication trace");
        }
        CheckSyncOrder.changes(directory);
        Vars.net = client;
        System.out.println("OK replication groups=10 actors=" + actors + " packets=" + snapshots);
    }
}
