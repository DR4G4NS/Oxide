import java.io.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.gen.*;
import mindustry.net.*;

/** Compare direct replies after every combination of connection and player state. */
public final class CheckDiagnostics {
    static final class Peer extends NetConnection {
        final DataInputStream in;
        int count;

        Peer(DataInputStream in) {
            super("127.0.0.1");
            this.in = in;
        }

        public void close() {}

        public void send(Object packet, boolean reliable) {
            try {
                if (reliable != in.readBoolean())
                    throw new AssertionError("wrong transport at reply " + count);
                int length = in.readUnsignedShort();
                byte[] rust = in.readNBytes(length);
                var official = ByteBuffer.allocate(128);
                CheckRoundState.codec.write(official, packet);
                var jar = Arrays.copyOf(official.array(), official.position());
                if (rust.length != length || !Arrays.equals(rust, jar))
                    throw new AssertionError("reply " + count + " differs at byte " + Arrays.mismatch(rust, jar));
                var frame = ByteBuffer.wrap(rust);
                Net sender = Vars.net;
                Packet decoded;
                try {
                    Vars.net = CheckRoundState.recipient;
                    decoded = (Packet)CheckRoundState.codec.read(frame);
                    decoded.handled();
                } finally {
                    Vars.net = sender;
                }
                if (decoded.getClass() != packet.getClass() || frame.hasRemaining())
                    throw new AssertionError("bad diagnostic frame at reply " + count);
                count++;
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
        }
    }

    public static void main(String[] args) throws Exception {
        var root = Path.of(args[0]);
        CheckRoundState.init(root);
        try (var input = new DataInputStream(Files.newInputStream(root.resolve("diagnostics.bin")))) {
            var peer = new Peer(input);
            var player = peer.player = Player.create();
            player.con = peer;
            for (int bits = 0; bits < 16; bits++) {
                peer.hasDisconnected = (bits & 1) != 0;
                peer.hasConnected = (bits & 2) != 0;
                if ((bits & 4) != 0) {
                    if (!player.isAdded()) player.add();
                } else if (player.isAdded()) {
                    player.remove();
                }
                peer.hasBegunConnecting = (bits & 8) != 0;
                for (int id : new int[]{-1, 0, 42, Integer.MAX_VALUE}) {
                    peer.lastReceivedClientSnapshot = id;
                    NetServer.requestDebugStatus(player);
                }
            }
            if (peer.count != 128 || input.read() != -1)
                throw new AssertionError("incomplete debug status comparison");
            System.out.println("OK status build=" + Version.buildString() + " flags=16 replies=" + peer.count);
        }
    }
}
