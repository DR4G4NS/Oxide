import arc.Core;
import arc.Settings;
import arc.net.FrameworkMessage;
import arc.struct.Seq;
import java.io.*;
import java.net.*;
import java.nio.ByteBuffer;
import java.util.Base64;
import java.util.zip.InflaterInputStream;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.gen.*;
import mindustry.net.ArcNetProvider;
import mindustry.net.Net;
import mindustry.net.Packets;
import mindustry.net.Packets.KickReason;

/** A real TCP/UDP voter. Bind each participant to a separate loopback address. */
public final class SmokeVotes implements AutoCloseable {
    static InetSocketAddress endpoint;
    final ArcNetProvider.PacketSerializer codec = new ArcNetProvider.PacketSerializer();
    final Socket socket = new Socket();
    final DatagramSocket udp;
    final DataInputStream input;
    final DataOutputStream output;
    final ByteBuffer buffer = ByteBuffer.allocate(65536);
    final String name;

    SmokeVotes(int index, String name) throws Exception {
        this(index, name, true);
    }

    SmokeVotes(int index, String name, boolean login) throws Exception {
        this.name = name;
        var local = new InetSocketAddress("127.0.0." + (index + 1), 0);
        udp = new DatagramSocket(local);
        socket.bind(local);
        socket.setSoTimeout(8000);
        socket.connect(endpoint, 5000);
        input = new DataInputStream(socket.getInputStream());
        output = new DataOutputStream(socket.getOutputStream());
        var tcp = (FrameworkMessage.RegisterTCP)read();
        var registration = new FrameworkMessage.RegisterUDP();
        registration.connectionID = tcp.connectionID;
        codec.write(buffer.clear(), registration);
        udp.send(new DatagramPacket(buffer.array(), buffer.position(), endpoint));
        if (!(read() instanceof FrameworkMessage.RegisterUDP)) throw new AssertionError("UDP registration");
        if (login) login(index);
    }

    void login(int index) throws Exception {
        var packet = new Packets.ConnectPacket();
        packet.versionType = Version.type;
        packet.mods = new Seq<>();
        packet.name = name;
        packet.locale = "en";
        packet.uuid = Base64.getEncoder().encodeToString(ByteBuffer.allocate(8).putLong(index).array());
        packet.usid = "smoke-vote-" + index;
        packet.color = 0xffa665ff;
        send(packet);
    }

    void send(Object packet) throws IOException {
        codec.write(buffer.clear(), packet);
        output.writeShort(buffer.position());
        output.write(buffer.array(), 0, buffer.position());
        output.flush();
    }

    Object read() throws IOException {
        int size = input.readUnsignedShort();
        input.readFully(buffer.array(), 0, size);
        return codec.read(buffer.clear().limit(size));
    }

    void join() throws Exception {
        readWorld();
        send(new ConnectConfirmCallPacket());
    }

    void readWorld() throws Exception {
        var stream = new ByteArrayOutputStream();
        int id = -1, length = -1;
        while (stream.size() != length) {
            Object packet = read();
            if (packet instanceof Packets.StreamBegin begin) {
                id = begin.id;
                length = begin.total;
            } else if (packet instanceof Packets.StreamChunk chunk && chunk.id == id) {
                stream.writeBytes(chunk.data);
            } else if (packet instanceof KickCallPacket2 k) {
                k.handled();
                throw new AssertionError("rejected " + name + ": " + k.reason);
            }
        }
        try (var world = new InflaterInputStream(new ByteArrayInputStream(stream.toByteArray()))) {
            if (world.transferTo(OutputStream.nullOutputStream()) == 0) throw new AssertionError("empty map");
        }
    }

    void chat(String message) throws IOException {
        var packet = new SendChatMessageCallPacket();
        packet.message = message;
        send(packet);
    }

    void expect(String text, KickReason reason) throws Exception {
        long deadline = System.nanoTime() + 8_000_000_000L;
        while (System.nanoTime() < deadline) {
            Object packet = read();
            if (packet instanceof SendMessageCallPacket m) {
                m.handled();
                if (text != null && m.message.contains(text)) return;
            } else if (packet instanceof SendMessageCallPacket2 m) {
                m.handled();
                if (m.unformatted != null || m.playersender != null) throw new AssertionError("private reply");
                if (text != null && m.message.contains(text)) return;
            } else if (packet instanceof Packets.StreamBegin && reason != null) {
                throw new AssertionError(name + " received a world instead of " + reason);
            } else if (packet instanceof KickCallPacket2 k) {
                k.handled();
                if (k.reason != reason) throw new AssertionError(name + " unexpected " + k.reason);
                return;
            }
        }
        throw new AssertionError(name + " missing " + text + " " + reason);
    }

    // A queued override keeps a real client connected. The next game
    // has no override, and must end with a gameover kick and EOF.
    void rounds() throws Exception {
        join();
        expect("has connected.", null);
        var diagnostics = new TransferStatus(this);
        diagnostics.camera(41, false);
        diagnostics.check("join", 14, 41, false);
        // NetServer ignores chat during the first 500 ms.
        Thread.sleep(650);
        chat("/sync");
        long deadline = System.nanoTime() + 8_000_000_000L;
        while (!(read() instanceof WorldDataBeginCallPacket)) {
            if (System.nanoTime() >= deadline) throw new AssertionError("missing /sync");
        }
        diagnostics.transfer("sync", 14, 41, 52);
        System.out.println("ROUND joined");
        socket.setSoTimeout(20000);
        String notice = "[accent]The \uf77d[#f25555ff]crux[] team is victorious![]\n\n"
            + "Next selected map: [accent]Veins[white].\nNew game begins in 1 seconds.";
        int phase = 0;
        long end = System.nanoTime() + 30_000_000_000L;
        while (System.nanoTime() < end) {
            Object packet = read();
            if (packet instanceof InfoMessageCallPacket info) {
                info.handled();
                if (phase != 0 || !notice.equals(info.message)) throw new AssertionError("notice " + info.message);
                phase++;
            } else if (packet instanceof UpdateGameOverCallPacket result) {
                result.handled();
                if (phase != 1 || result.winner.id != 2) throw new AssertionError("winner " + result.winner);
                phase++;
            } else if (packet instanceof GameOverCallPacket) {
                throw new AssertionError("desktop restart");
            } else if (packet instanceof WorldDataBeginCallPacket) {
                if (phase != 2) throw new AssertionError("unexpected reload at phase " + phase);
                diagnostics.transfer("reload", 10, 52, 74);
                System.out.println("ROUND reloaded");
                phase++;
            } else if (packet instanceof KickCallPacket2 kick) {
                kick.handled();
                if (phase != 3 || kick.reason != KickReason.gameover || input.read() != -1)
                    throw new AssertionError("phase " + phase + " kick " + kick.reason);
                System.out.println("OK rounds client=" + Version.buildString() + " maps=2 winner=2 kick=4");
                return;
            }
        }
        throw new AssertionError("incomplete round transition " + phase);
    }

    static void moderation() throws Exception {
        try (var observer = new SmokeVotes(11, "[green]Sage");
             var upper = new SmokeVotes(13, "Iris");
             var lower = new SmokeVotes(12, "iris");
             var tail = new SmokeVotes(14, "IrIs")) {
            for (var player : new SmokeVotes[]{observer, upper, lower, tail}) {
                player.join();
                observer.expect(player.name + "[accent] has connected.", null);
            }
            Thread.sleep(650);
            for (var player : new SmokeVotes[]{lower, upper, observer, tail}) {
                player.chat("/help 1");
                player.expect("Commands Page", null);
            }
            System.out.println("ADMIN_KICK_READY");
            String notice = "[scarlet]Iris[scarlet] has been kicked by the server.";
            upper.expect(notice, null);
            upper.expect(null, KickReason.kick);
            observer.expect(notice, null);
            observer.expect("Iris[accent] has disconnected.", null);
            tail.expect(notice, null);
            lower.expect(notice, null);
            lower.chat("/help ２");
            lower.expect("must be a number between", null);
            try (var again = new SmokeVotes(13, "Iris")) {
                again.expect(null, KickReason.recentKick);
            }
            System.out.println("ADMIN_BAN_READY");
            // Removing Iris moves IrIs ahead of iris. A ban uses
            // case-insensitive comparison in the new player order.
            String banned = "[scarlet]IrIs has been banned.";
            tail.expect(banned, null);
            tail.expect(null, KickReason.banned);
            lower.expect(banned, null);
            observer.expect(banned, null);
            observer.expect("IrIs[accent] has disconnected.", null);
            // The address is banned on Connect, before a second UUID
            // can be supplied in a ConnectPacket.
            try (var again = new SmokeVotes(14, "IrIs", false)) {
                again.expect(null, KickReason.banned);
            }
            System.out.println("OK moderation client=" + Version.buildString() +
                " notices=7 departures=2 kicked=1 banned=1 rejections=2");
        }
    }

    public void close() throws IOException {
        udp.close();
        socket.close();
    }

    public static void main(String[] args) throws Exception {
        endpoint = new InetSocketAddress("127.0.0.1", Integer.parseInt(args[0]));
        Vars.headless = true;
        Core.settings = new Settings();
        Core.app = new arc.mock.MockApplication();
        Version.init();
        Vars.net = new Net(null);
        Groups.init();
        if (args.length == 2 && args[1].equals("rounds")) {
            try (var peer = new SmokeVotes(1, "Aspen")) {
                peer.rounds();
            }
            return;
        }
        if (args.length == 2 && args[1].equals("moderation")) {
            moderation();
            return;
        }
        boolean policy = args.length == 2 && args[1].equals("policy");
        String target = policy ? "Iris" : "Bob";
        try (var a = new SmokeVotes(1, policy ? "Aspen" : "Iris"); var b = new SmokeVotes(2, target);
                var c = new SmokeVotes(3, "Ash")) {
            a.join();
            b.join();
            c.join();
            // Official chat ignores connections less than 500 ms old.
            Thread.sleep(650);
            if (policy) {
                a.chat("/help １");
                a.expect("Commands Page", null);
                c.chat("/help -2147483648");
                c.expect("'page' must be a number.", null);
                try (var conflict = new SmokeVotes(4, "[red]ırİs")) {
                    conflict.expect(null, KickReason.nameInUse);
                }
                try (var over = new SmokeVotes(5, "Birch", false)) {
                    System.out.println("VOTE_CAP_READY");
                    a.expect("limit-applied", null);
                    over.login(5);
                    over.expect(null, KickReason.playerLimit);
                }
                // A socket registered after the limit was lowered instead
                // receives the ArcNet acknowledgement and an immediate EOF.
                try (var full = new SmokeVotes(6, "Pine", false)) {
                    if (full.input.read() != -1) throw new AssertionError("expected full server EOF");
                }
                System.out.println("OK limits nameInUse=true playerLimit=true pages=2 registeredEOF=true");
            }
            a.chat(policy ? "/votekick ırİs blocked power" : "/votekick bob blocked power");
            a.expect("(1/2)", null);
            b.expect("blocked power", null);
            c.expect("(1/2)", null);
            b.chat("/vote y");
            b.expect("own trial", null);
            c.chat("/vote no");
            a.expect("(0/2)", null);
            c.chat("/vote YES");
            a.expect("60 minutes", null);
            c.expect("60 minutes", null);
            b.expect(null, KickReason.vote);
            // At capacity, receiving the kick can precede release of the
            // ArcNet slot. Both peers must see the departure before the
            // reconnect can exercise the typed cooldown rejection.
            a.expect(target + "[accent] has disconnected.", null);
            c.expect(target + "[accent] has disconnected.", null);
            try (var reconnect = new SmokeVotes(2, target)) {
                reconnect.expect(null, KickReason.recentKick);
            }
            System.out.println("OK votes client=" + Version.buildString() + " players=3 vote=true recentKick=true departures=2");
        }
    }
}

/** Observe the connection between the final stream chunk and ConnectConfirm. */
final class TransferStatus {
    record Status(int flags, int snapshot) {}
    final SmokeVotes peer;
    long token = 7000;

    TransferStatus(SmokeVotes peer) {
        this.peer = peer;
    }

    void send(Object packet, boolean datagram) throws IOException {
        if (datagram) {
            peer.codec.write(peer.buffer.clear(), packet);
            peer.udp.send(new DatagramPacket(peer.buffer.array(), peer.buffer.position(), SmokeVotes.endpoint));
        } else {
            peer.send(packet);
        }
    }

    void camera(int id, boolean datagram) throws Exception {
        var sample = new ClientSnapshotCallPacket();
        sample.snapshotID = id;
        sample.unitID = -1;
        sample.dead = true;
        sample.x = sample.viewX = sample.pointerX = 324f;
        sample.y = sample.viewY = sample.pointerY = 800f;
        sample.viewWidth = sample.viewHeight = 800f;
        sample.plans = new arc.struct.Queue<>();
        send(sample, datagram);
    }

    void transfer(String phase, int flags, int prior, int sample) throws Exception {
        peer.readWorld();
        check(phase + "-start", flags, prior, false);
        // Send the early input and both probes on the same loopback socket.
        // Wait for both replies before confirming on the other transport.
        camera(sample, true);
        camera(sample - 1, true); // A stale sample cannot move the acknowledgement backwards.
        check(phase + "-early", flags, sample, true);
        peer.send(new ConnectConfirmCallPacket());
        check(phase + "-confirmed", 14, sample, false);
    }

    void check(String stage, int flags, int snapshot, boolean datagramInput) throws Exception {
        var expected = new Status(flags, snapshot);
        var ping = new PingCallPacket();
        ping.time = ++token;
        send(new RequestDebugStatusCallPacket(), datagramInput);
        send(ping, datagramInput);
        Status tcp = null, udp = null;
        boolean echoed = false;
        long end = System.nanoTime() + 6_000_000_000L;
        int previous = peer.socket.getSoTimeout();
        int datagramTimeout = peer.udp.getSoTimeout();
        peer.socket.setSoTimeout(5000);
        peer.udp.setSoTimeout(5000);
        try {
            while (System.nanoTime() < end && (tcp == null || !echoed)) {
                var packet = peer.read();
                if (packet instanceof DebugStatusClientCallPacket status) {
                    status.handled();
                    tcp = new Status(status.value, status.lastClientSnapshot);
                } else if (packet instanceof PingResponseCallPacket reply) {
                    reply.handled();
                    if (reply.time != token) throw new AssertionError("wrong ping " + reply.time);
                    echoed = true;
                }
            }
            while (System.nanoTime() < end && udp == null) {
                var datagram = new DatagramPacket(peer.buffer.array(), peer.buffer.capacity());
                peer.udp.receive(datagram);
                var packet = peer.codec.read(peer.buffer.clear().limit(datagram.getLength()));
                if (packet instanceof DebugStatusClientUnreliableCallPacket status) {
                    status.handled();
                    udp = new Status(status.value, status.lastClientSnapshot);
                }
            }
        } catch (SocketTimeoutException timeout) {
            throw new AssertionError(stage + " timed out ping=" + echoed + " tcp=" + tcp + " udp=" + udp, timeout);
        } finally {
            peer.socket.setSoTimeout(previous);
            peer.udp.setSoTimeout(datagramTimeout);
        }
        if (!echoed || !expected.equals(tcp) || !expected.equals(udp)) {
            throw new AssertionError(stage + " expected " + expected + " ping=" + echoed + " tcp=" + tcp + " udp=" + udp);
        }
        System.out.println("DIAG " + stage + " ping=" + echoed + " tcp=" + tcp + " udp=" + udp);
    }
}
