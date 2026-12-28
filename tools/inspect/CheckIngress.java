import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import mindustry.core.Version;
import mindustry.gen.Player;
import mindustry.net.*;

/** Check the JAR's actual registry and generated input readers. Extending
 * Packet exposes the shared reader's cursor so an unread tail cannot pass. */
public final class CheckIngress extends Packet {
    static final class Peer extends NetConnection {
        Peer() {
            super("127.0.0.1");
            player = Player.create();
            player.con = this;
            hasBegunConnecting = true;
        }
        public void close() { throw new AssertionError("unexpected close"); }
        public void send(Object packet, boolean reliable) {
            throw new AssertionError("unsolicited " + packet.getClass());
        }
    }

    public static void main(String[] args) throws Exception {
        Path root = Path.of(args[0]);
        CheckRoundState.init(root);
        CheckShipping.init();
        int valid = 0, dispatched = 0;
        try (var src = new DataInputStream(Files.newInputStream(root.resolve("ingress.bin")))) {
            for (boolean joined : new boolean[]{false, true}) {
                for (int id = 0; id <= 172; id++) {
                    Packet p = Net.newPacket((byte)id);
                    boolean expected = p.allow(true) && (joined || p.getPriority() == Packet.priorityHigh);
                    if (expected != src.readBoolean())
                        throw new AssertionError("endpoint/priority differs on " + id + " " + p.getClass() + " joined=" + joined);
                }
            }
            var peer = new Peer();
            int cases = src.readUnsignedShort();
            for (int n = 0; n < cases; n++) {
                byte id = src.readByte();
                boolean rust = src.readBoolean();
                byte[] data = new byte[src.readUnsignedShort()];
                src.readFully(data);
                Packet p = Net.newPacket(id);
                boolean decoded;
                var in = new DataInputStream(new ByteArrayInputStream(data));
                p.read(new Reads(in), data.length);
                try {
                    p.handled();
                    decoded = in.available() == 0 && BAIS.available() == 0;
                } catch (RuntimeException malformed) {
                    decoded = false;
                }
                if (decoded != rust)
                    throw new AssertionError("case " + n + " " + p.getClass() + " length=" + data.length + " Rust=" + rust);
                if (decoded) {
                    valid++;
                    if (id == 94 || id == 101) {
                        peer.hasConnected = false;
                        p.handleServer(peer);
                    }
                    // In vanilla the other callbacks only dispatch UI
                    // events. No connection should get a reply.
                    peer.hasConnected = true;
                    p.handleServer(peer);
                    dispatched++;
                    if (!peer.hasConnected || peer.receivingAssets || peer.determiningAssets)
                        throw new AssertionError("connection changed after " + p.getClass());
                }
            }
            if (src.read() != -1 || valid == 0 || valid == cases)
                throw new AssertionError("incomplete callback set");
            System.out.println("OK ingress build=" + Version.buildString() + " decisions=346 callbacks=" + cases + " valid=" + valid + " dispatched=" + dispatched);
        }
    }
}
