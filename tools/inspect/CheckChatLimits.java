import arc.Core;
import arc.Settings;
import arc.util.io.Writes;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.*;
import mindustry.net.Administration.Config;
import mindustry.net.Packets.KickReason;

/** Compare both levels of server chat throttling, including packet and message boundaries. */
public final class CheckChatLimits {
    static int attempts, delivered, suppressed, floods, kicks;
    static byte[] response;

    static void accept(Object packet, boolean reliable) {
        if (!reliable || !(packet instanceof SendMessageCallPacket2 m) || response.length != 0)
            throw new AssertionError("unexpected packet " + packet);
        var stream = new ByteArrayOutputStream();
        stream.write(Net.getPacketId(m));
        m.write(Writes.get(new DataOutputStream(stream)));
        response = stream.toByteArray();
        if (m.playersender == null) suppressed++; else delivered++;
    }

    static final class Server extends Net {
        Server() { super(null); }
        public boolean server() { return true; }
        public boolean client() { return false; }
        public boolean active() { return true; }
        public void send(Object obj, boolean reliable) { accept(obj, reliable); }
    }

    static final class Client extends NetConnection {
        String kick = "";
        boolean blacklisted;
        Client(int id) {
            super("10.0.0." + id);
            uuid = "chat-" + id;
            hasConnected = true;
        }
        public void close() {}
        public void send(Object packet, boolean reliable) { accept(packet, reliable); }
        public void kick(KickReason reason, long duration) {
            kick = reason.name() + " " + duration;
            floods++;
        }
        public void kick(String reason, long duration) {
            kick = reason + " " + duration;
            kicks++;
        }
        public void blacklist() { blacklisted = true; }
    }

    static byte[] block(DataInputStream in) throws IOException {
        byte[] bytes = new byte[in.readInt()];
        in.readFully(bytes);
        return bytes;
    }

    static void scenario(DataInputStream in, int id) throws Exception {
        var c = new Client(id);
        Player p = c.player = Player.create();
        p.name = "Tester";
        p.color.set(0x55cc88ff);
        p.id = 777;
        p.team(Team.sharded);
        p.admin = in.readBoolean();
        p.con = c;
        Vars.netServer.admins.updatePlayerJoined(c.uuid, c.address, p.name);
        p.add();
        Config.antiSpam.set(in.readBoolean());
        Config.chatSpamLimit.set(in.readUnsignedByte());
        Config.messageRateLimit.set(in.readUnsignedByte());
        Config.messageSpamKick.set(in.readUnsignedByte());
        int early = in.readUnsignedByte();
        int total = in.readUnsignedByte();
        for (int step = 0; step < total; step++) {
            String message = new String(block(in), StandardCharsets.UTF_8);
            c.connectTime = arc.util.Time.millis() + (step < early ? 1000 : -1000);
            response = new byte[0];
            attempts++;
            try {
                NetClient.sendChatMessage(p, message);
                if (message.length() > 150) throw new AssertionError("accepted an oversized message");
            } catch (RuntimeException error) {
                if (message.length() <= 150 || !error.getClass().getSimpleName().equals("ValidateException")) throw error;
            }
            byte[] packet = block(in);
            String outcome = new String(block(in), StandardCharsets.UTF_8);
            String actual = c.kick.isEmpty() ? "" : c.kick + " " + c.blacklisted;
            if (!Arrays.equals(packet, response) || !actual.equals(outcome)) {
                throw new AssertionError("case=" + id + " step=" + step + " text=" + message
                    + "\nOxide " + outcome + " bytes=" + Arrays.toString(packet)
                    + "\nJAR " + actual + " bytes=" + Arrays.toString(response));
            }
        }
        p.remove();
    }

    public static void main(String[] args) throws Exception {
        Vars.headless = true;
        Core.app = new arc.mock.MockApplication();
        Core.settings = new Settings();
        Version.init();
        Vars.net = new Server();
        Vars.netServer = new NetServer();
        Vars.state = new GameState();
        Groups.init();
        Config.logCommands.set(false);
        if (!Config.antiSpam.bool() || Config.chatSpamLimit.num() != 20 || Config.packetSpamLimit.num() != 300
                || Config.messageRateLimit.num() != 0 || Config.messageSpamKick.num() != 3
                || Config.interactRateLimit.num() != 25 || Config.interactRateWindow.num() != 6
                || Config.interactRateKick.num() != 60 || Vars.maxTextLength != 150)
            throw new AssertionError("headless rate defaults changed");
        try (var in = new DataInputStream(Files.newInputStream(Path.of(args[0], "chat-limits.bin")))) {
            int cases = in.readUnsignedByte();
            for (int i = 0; i < cases; i++) scenario(in, i);
            if (in.read() != -1) throw new AssertionError("trailing chat limits data");
            System.out.printf("OK chat limits build=%s cases=%d attempts=%d delivered=%d warnings=%d floods=%d kicks=%d%n",
                Version.buildString(), cases, attempts, delivered, suppressed, floods, kicks);
        }
    }
}
