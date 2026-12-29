import arc.net.ArcNet;
import arc.net.FrameworkMessage;
import arc.net.Server;
import java.io.*;
import java.net.*;
import java.nio.ByteBuffer;
import java.nio.channels.DatagramChannel;
import java.nio.channels.ServerSocketChannel;
import java.nio.file.*;
import java.util.ArrayList;
import mindustry.core.Version;
import mindustry.net.ArcNetProvider;

/** Exercise the registry and framework readers, then the real transport
 * boundary on ephemeral loopback sockets. No external service is used. */
public final class CheckRegistry {
    static final ArcNetProvider.PacketSerializer codec = new ArcNetProvider.PacketSerializer();

    static Object field(Object owner, String key) throws ReflectiveOperationException {
        var field = owner.getClass().getDeclaredField(key);
        field.setAccessible(true);
        return field.get(owner);
    }

    static boolean decoded(ByteBuffer data) {
        try {
            return codec.read(data) != null && !data.hasRemaining();
        } catch (RuntimeException rejected) {
            return false;
        }
    }

    static void compare(DataInputStream in) throws IOException {
        for (int id = 173; id <= 255; ++id) {
            if (id == 254) continue;
            if (in.readUnsignedByte() != id || decoded(ByteBuffer.wrap(new byte[]{(byte)id, 0, 0, 0})))
                throw new AssertionError("registry ID " + id);
        }
        int count = 0;
        for (int type = 0; type <= 255; ++type) {
            for (int length = 0; length <= 7; ++length) {
                var data = ByteBuffer.allocate(2 + length);
                data.put(0,(byte)-2).put(1,(byte)type);
                boolean ok = decoded(data);
                if (ok != in.readBoolean())
                    throw new AssertionError("framework kind=" + type + " bytes=" + length);
                if (ok) ++count;
            }
        }
        for (int flag = 0; flag <= 255; ++flag) {
            var data = ByteBuffer.allocate(7).put((byte)-2).put((byte)0).putInt(-103).put((byte)flag).flip();
            var ping = (FrameworkMessage.Ping)codec.read(data);
            if (ping.id != -103 || ping.isReply != in.readBoolean() || data.hasRemaining())
                throw new AssertionError("reply flag " + flag);
        }
        if (count != 5 || in.read() != -1) throw new AssertionError("incomplete registry comparison");
    }

    static void exchange() throws Exception {
        var local = new InetSocketAddress(InetAddress.getByName("127.0.0.1"), 0);
        var server = new Server(4096, 4096, codec);
        var previous = ArcNet.errorHandler;
        var errors = new ArrayList<Throwable>();
        ArcNet.errorHandler = errors::add;
        try (var tcp = new Socket(); var udp = new DatagramSocket(local)) {
            server.bind(local, local);
            var listener = (ServerSocketChannel)field(server,"serverChannel");
            var socket = (DatagramChannel)field(field(server,"udp"),"datagramChannel");
            tcp.connect(listener.getLocalAddress(), 2000);
            tcp.setSoTimeout(2000);
            var in = new DataInputStream(tcp.getInputStream());
            var out = new DataOutputStream(tcp.getOutputStream());
            for (int i = 0; i < 100 && in.available() < 8; i++) server.update(20);
            if (in.readUnsignedShort() != 6 || in.readByte() != -2 || in.readByte() != 4)
                throw new AssertionError("TCP registration");
            int id = in.readInt();
            byte[] register = ByteBuffer.allocate(6).put((byte)-2).put((byte)3).putInt(id).array();
            udp.send(new DatagramPacket(register,register.length,socket.getLocalAddress()));
            for (int i = 0; i < 100 && server.getConnections().length == 0; i++) server.update(20);
            if (server.getConnections().length != 1 || !errors.isEmpty()) throw new AssertionError("UDP registration " + errors);
            byte[] unknown = {(byte)200,0,0,0};
            udp.send(new DatagramPacket(unknown,unknown.length,socket.getLocalAddress()));
            for (int i = 0; i < 100 && errors.isEmpty(); i++) server.update(20);
            if (errors.size() != 1 || !errors.get(0).getMessage().contains("UDP") || server.getConnections().length != 1)
                throw new AssertionError("UDP isolation " + errors);
            out.writeShort(unknown.length);
            out.write(unknown);
            out.flush();
            for (int i = 0; i < 100 && server.getConnections().length != 0; i++) server.update(20);
            if (errors.size() != 2 || !errors.get(1).getMessage().contains("TCP") || server.getConnections().length != 0)
                throw new AssertionError("TCP disconnect " + errors);
        } finally {
            ArcNet.errorHandler = previous;
            server.dispose();
        }
    }

    public static void main(String[] args) throws Exception {
        var dir = Path.of(args[0]);
        CheckRoundState.init(dir);
        try (var input = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("registry.bin"))))) {
            compare(input);
        }
        exchange();
        CheckWorldStreams.verify(dir);
        System.out.println("OK registry build=" + Version.buildString()
            + " unknown=82 framework=2048 replies=256 udpIsolated=1 tcpClosed=1");
    }
}
