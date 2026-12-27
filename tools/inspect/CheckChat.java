import arc.Core;
import arc.Settings;
import arc.util.Ratekeeper;
import arc.util.io.Writes;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.core.GameState;
import mindustry.core.NetClient;
import mindustry.core.NetServer;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Groups;
import mindustry.gen.Player;
import mindustry.gen.SendMessageCallPacket2;
import mindustry.net.Net;
import mindustry.net.NetConnection;

/** Exercise chat through NetClient with four remote connections and all team colors. */
public final class CheckChat {
    static int responses, team, admin, privateReplies;

    static class Network extends Net {
        Network() { super(null); }
        public boolean active() { return true; }
        public boolean server() { return true; }
        public boolean client() { return false; }
        public void send(Object packet, boolean reliable) {
            throw new AssertionError("unexpected broadcast " + packet.getClass().getName());
        }
    }

    static final class Client extends NetConnection {
        byte[] received = new byte[0];
        Client(int i) {
            super("10.0.0." + (i+1));
            uuid = "uuid-" + i;
            connectTime -= 1000;
            hasConnected = true;
        }
        public void close() {}
        public void send(Object packet, boolean reliable) {
            if (!(packet instanceof SendMessageCallPacket2 p) || !reliable || received.length > 0)
                throw new AssertionError("unexpected packet " + packet);
            var out = new ByteArrayOutputStream();
            out.write(Net.getPacketId(p));
            p.write(Writes.get(new DataOutputStream(out)));
            received = out.toByteArray();
            responses++;
            if (p.playersender == null) privateReplies++;
            else if (p.message.contains("<T>")) team++;
            else if (p.message.contains("<A>")) admin++;
        }
    }

    static String describe(byte[] bytes) {
        return new String(bytes, StandardCharsets.UTF_8).replace("\0", ".");
    }

    static byte[] block(DataInputStream in) throws IOException {
        byte[] bytes = new byte[in.readInt()];
        in.readFully(bytes);
        return bytes;
    }

    static void replay(DataInputStream in) throws Exception {
        var clients = new Client[4];
        for (int i = 0; i < clients.length; i++) {
            var c = clients[i] = new Client(i);
            var p = c.player = Player.create();
            p.id = in.readInt();
            p.color.set(in.readInt());
            p.name = new String(block(in), StandardCharsets.UTF_8);
            p.admin = in.readBoolean();
            p.con = c;
            Vars.netServer.admins.updatePlayerJoined(p.uuid(), p.ip(), p.name);
            p.add();
        }
        int steps = in.readInt();
        for (int step = 0; step < steps; step++) {
            int faction = in.readUnsignedByte();
            Client actor = clients[in.readUnsignedByte()];
            String message = new String(block(in), StandardCharsets.UTF_8);
            for (int slot = 0; slot < clients.length; slot++) {
                clients[slot].player.team(Team.get((faction + slot / 2) & 255));
                clients[slot].received = new byte[0];
            }
            // Isolate command parsing and routing from the per-connection packet budget.
            actor.chatRate = new Ratekeeper();
            NetClient.sendChatMessage(actor.player, message);
            for (int slot = 0; slot < clients.length; slot++) {
                byte[] expected = block(in);
                byte[] actual = clients[slot].received;
                if (!Arrays.equals(expected, actual)) {
                    throw new AssertionError("step=" + step + " team=" + faction + " slot=" + slot +
                        " input=" + message + "\nOxide " + describe(expected) + "\nJAR " + describe(actual));
                }
            }
        }
        if (in.read() != -1) throw new AssertionError("trailing chat data");
        System.out.printf("OK chat build=%s commands=%d recipients=%d team=%d admin=%d private=%d%n",
            Version.buildString(), steps, responses, team, admin, privateReplies);
    }

    public static void main(String[] args) throws Exception {
        Vars.headless = true;
        Core.app = new arc.mock.MockApplication();
        Core.settings = new Settings();
        Version.init();
        Vars.net = new Network();
        Vars.netServer = new NetServer();
        Vars.state = new GameState();
        Groups.init();
        mindustry.net.Administration.Config.logCommands.set(false);
        try (var in = new DataInputStream(Files.newInputStream(Path.of(args[0], "chat.bin")))) {
            replay(in);
        }
    }
}
