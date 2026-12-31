import arc.Core;
import arc.util.Timekeeper;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.*;

/** Deliver real client plan batches to the generated RPC and ask NetServer
 * to flush in a paused game. Control elapsed wall time without sleeping. */
public final class CheckPlanPreviews {
    private static final int[] connections = {11, 17, Integer.MAX_VALUE, Integer.MIN_VALUE};
    private static final List<Peer> peers = new ArrayList<>();
    private static final Deque<Delivery> actual = new ArrayDeque<>();
    private static Timekeeper timer;
    private static int requests, poll, frames, plans, empty;

    private record Delivery(int target, byte[] packet) {}

    private static final class Peer extends NetConnection {
        private final int connection;
        Peer(int id) {
            super("127.0.0.1");
            connection = id;
            hasConnected = true;
        }
        public void close() {}
        public void send(Object message, boolean reliable) {
            if (!(message instanceof ClientPlanSnapshotReceivedCallPacket packet)) return;
            if (reliable) throw new AssertionError("preview transport");
            var buffer = new ByteArrayOutputStream();
            var out = Writes.get(new DataOutputStream(buffer));
            out.b(Net.getPacketId(packet));
            packet.write(out);
            actual.add(new Delivery(connection, buffer.toByteArray()));
        }
    }

    private static byte[] blob(DataInputStream in) throws IOException {
        int length = in.readUnsignedShort();
        byte[] data = new byte[length];
        in.readFully(data);
        return data;
    }

    private static void setup(Path dir) throws Exception {
        CheckRoundState.init(dir);
        Vars.world.setGenerating(true);
        Groups.clear();
        CheckShipping.init();
        Vars.world.setGenerating(false);
        Vars.state.set(GameState.State.paused);
        Core.settings.put("blocksync", false);
        for (int id : connections) {
            var peer = new Peer(id);
            var p = peer.player = Player.create();
            p.con = peer;
            p.id = id + 1_000_000;
            p.team(id == Integer.MAX_VALUE ? Team.get(5) : Team.sharded);
            p.add();
            peers.add(peer);
        }
        Vars.net = CheckForwarding.server(peers);
        Vars.state.teams.updateTeamStats();
        var gate = NetServer.class.getDeclaredField("planPreviewSyncTime");
        gate.setAccessible(true);
        timer = (Timekeeper)gate.get(null);
        var interval = Timekeeper.class.getDeclaredField("intervalMs");
        interval.setAccessible(true);
        if (interval.getLong(timer) != 500 || Vars.maxPlayerPreviewPlans != 1000)
            throw new AssertionError("preview intervals or limits changed");
    }

    private static void receive(DataInputStream in) throws Exception {
        var data = blob(in);
        var packet = Net.newPacket((byte)27);
        packet.read(new Reads(new DataInputStream(new ByteArrayInputStream(data))), data.length);
        packet.handled();
        packet.handleServer(peers.get(0));
        if (!actual.isEmpty()) throw new AssertionError("preview sent before sync");
        requests++;
    }

    private static void sync(DataInputStream in) throws Exception {
        poll++;
        boolean due = in.readBoolean(), mature = in.readBoolean();
        var last = Timekeeper.class.getDeclaredField("lastTime");
        last.setAccessible(true);
        last.setLong(timer, due ? 0L : Long.MAX_VALUE);
        peers.get(0).player.lastPreviewPlanTimestamp = mature ? 0L : Long.MAX_VALUE;
        Vars.netServer.snapshotSyncTime = Long.MAX_VALUE;
        Vars.netServer.update();
        int count = in.readUnsignedShort();
        if (count != actual.size())
            throw new AssertionError("poll " + poll + " frames Rust=" + count + " JAR=" + actual.size());
        while (!actual.isEmpty()) {
            var frame = actual.removeFirst();
            int target = in.readInt();
            byte[] rust = blob(in);
            if (frame.target != target || !Arrays.equals(frame.packet, rust))
                throw new AssertionError("poll " + poll + " frame " + frames +
                    " target Rust=" + target + " JAR=" + frame.target +
                    " first different byte=" + Arrays.mismatch(rust, frame.packet));
            int n = java.nio.ByteBuffer.wrap(rust).getShort(9);
            if (n == 0) empty++;
            plans += n;
            frames++;
        }
    }

    public static void main(String[] args) throws Exception {
        var dir = Path.of(args[0]);
        setup(dir);
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("preview-" + Version.buildString() + ".bin"))))) {
            while (in.available() != 0) {
                switch (in.readUnsignedByte()) {
                    case 1 -> receive(in);
                    case 2 -> sync(in);
                    case 3 -> {
                        peers.get(0).player.team(Team.get(5));
                        Vars.state.teams.updateTeamStats();
                    }
                    default -> throw new IOException("invalid event");
                }
            }
        }
        System.out.println("OK plan previews build=" + Version.buildString() + " requests=" + requests
            + " polls=" + poll + " frames=" + frames + " empty=" + empty + " plans=" + plans);
    }
}
