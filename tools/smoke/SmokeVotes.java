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
        send(new ConnectConfirmCallPacket());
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
                join();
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
            try (var reconnect = new SmokeVotes(2, target)) {
                reconnect.expect(null, KickReason.recentKick);
            }
            System.out.println("OK votes client=" + Version.buildString() + " players=3 vote=true recentKick=true");
        }
    }
}
