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
            } else if (packet instanceof KickCallPacket2 k) {
                k.handled();
                if (k.reason != reason) throw new AssertionError(name + " unexpected " + k.reason);
                return;
            }
        }
        throw new AssertionError(name + " missing " + text + " " + reason);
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
        try (var a = new SmokeVotes(1, "Iris"); var b = new SmokeVotes(2, "Bob");
                var c = new SmokeVotes(3, "Ash")) {
            a.join();
            b.join();
            c.join();
            // Official chat ignores connections less than 500 ms old.
            Thread.sleep(650);
            a.chat("/votekick bob blocked power");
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
            try (var reconnect = new SmokeVotes(2, "Bob")) {
                reconnect.expect(null, KickReason.recentKick);
            }
            System.out.println("OK votes client=" + Version.buildString() + " players=3 vote=true recentKick=true");
        }
    }
}
