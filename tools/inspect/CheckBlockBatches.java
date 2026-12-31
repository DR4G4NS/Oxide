import arc.Events;
import arc.util.Time;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.Tile;

/** Play the same edits on a headless map. Compare the bytes, including
 * the building which puts a packet over the nominal size limit. */
final class CheckBlockBatches {
    record Frame(short count, byte[] body) {}
    private final List<Frame> sent = new ArrayList<>();
    private int samples, packets, buildings, overflowing, mismatches;
    private final Net sender = new Net(null) {
        public boolean active(){ return true; }
        public boolean server(){ return true; }
        public boolean client(){ return false; }
        public void send(Object message, boolean reliable) {
            if (message instanceof BlockSnapshotCallPacket p) {
                if (reliable) throw new AssertionError("reliable periodic block snapshot");
                sent.add(new Frame(p.amount, p.data.clone()));
            }
        }
    };

    private void sample(DataInputStream in) throws Exception {
        sent.clear();
        Vars.state.teams.updateTeamStats();
        Vars.netServer.writeBlockSnapshots();
        Vars.net = CheckRoundState.recipient;
        int n = in.readUnsignedShort();
        if (n != sent.size()) {
            System.err.println("step=" + samples + " packets Rust=" + n + " JAR=" + sent.size());
            mismatches++;
        }
        for (int i = 0; i < n; i++) {
            var buf = ByteBuffer.wrap(in.readNBytes(in.readUnsignedShort()));
            var packet = (BlockSnapshotCallPacket)CheckRoundState.codec.read(buf);
            packet.handled();
            if (buf.hasRemaining() || packet.amount <= 0) throw new AssertionError("bad frame");
            if (i >= sent.size()) continue;
            var expected = sent.get(i);
            int first = Arrays.mismatch(expected.body, packet.data);
            if (first >= 0 || packet.amount != expected.count) {
                if (mismatches++ < 8)
                    System.err.println("step=" + samples + " packet=" + i + " first byte=" + first
                        + " Rust=" + packet.amount + "/" + packet.data.length
                        + " JAR=" + expected.count + "/" + expected.body.length);
            }
            packets++;
            buildings += packet.amount;
            if (packet.data.length > 800) overflowing++;
        }
        Vars.net = sender;
        samples++;
    }

    private void replay(DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Vars.net = sender;
        Vars.netServer = new NetServer();
        Vars.state = new GameState();
        Vars.world.setGenerating(true);
        Vars.world.resize(40, 40).fill();
        for (int y = 0; y < 40; y++) for (int x = 0; x < 40; x++)
            Vars.world.tiles.set(x, y, new Tile(x, y, 33, 0, 0));
        Vars.world.setGenerating(false);
        Events.fire(new EventType.WorldLoadEvent());
        while (in.available() > 0) {
            switch (in.readUnsignedByte()) {
                case 0 -> Vars.world.tile(in.readInt()).setAir();
                case 1 -> Vars.world.tile(in.readInt()).setBlock(
                    Vars.content.block(in.readShort()), Team.get(in.readUnsignedByte()), 0);
                case 2 -> Vars.world.tile(in.readInt()).build.changeTeam(Team.get(in.readUnsignedByte()));
                case 3 -> sample(in);
                case 4 -> {
                    Vars.state.teams = new Teams();
                    Events.fire(new EventType.WorldLoadEvent());
                }
                default -> throw new AssertionError("bad edit");
            }
        }
        if (samples != 10 || packets != 27 || buildings != 861 || overflowing != 19 || mismatches > 0)
            throw new AssertionError("block packets=" + packets + " samples=" + samples
                + " over limit=" + overflowing + " mismatches=" + mismatches);
        System.out.println("OK block batches build=" + Version.buildString() + " samples=" + samples
            + " packets=" + packets + " buildings=" + buildings + " exceeding=" + overflowing);
    }

    static void check(Path root) throws Exception {
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(root.resolve("batches.bin"))))) {
            new CheckBlockBatches().replay(in);
        }
    }
}
