import arc.Core;
import arc.Settings;
import arc.util.Timer;
import java.io.DataInputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import mindustry.Vars;
import mindustry.core.NetServer;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Groups;
import mindustry.gen.Player;
import mindustry.gen.SendMessageCallPacket;
import mindustry.gen.SendMessageCallPacket2;
import mindustry.net.Administration.Config;
import mindustry.net.Net;
import mindustry.net.NetConnection;
import mindustry.net.Packets.KickReason;

/** Drive the registered commands and the scheduled timeout with in-process connections. */
public final class CheckVotes {
    record Event(int kind, String message) {}
    static final List<Event> events = new ArrayList<>();
    static int commands, replies, broadcasts, kicks, timeouts;
    static String active;
    static byte[] firstReply;

    static class Network extends Net {
        Network() { super(null); }
        public boolean active() { return true; }
        public boolean server() { return true; }
        public boolean client() { return false; }
        public void send(Object packet, boolean reliable) {
            if (packet instanceof SendMessageCallPacket p) {
                events.add(new Event(1, p.message));
                broadcasts++;
            }
        }
    }

    static class Connection extends NetConnection {
        Connection(String ip) { super(ip); }
        public void close() {}
        public void send(Object packet, boolean reliable) {
            if (packet instanceof SendMessageCallPacket2 p) {
                if (p.unformatted != null || p.playersender != null) throw new AssertionError("private metadata");
                if (!uuid.equals(active)) throw new AssertionError("private reply went to another session");
                events.add(new Event(0, p.message));
                if (replies == 0) {
                    var output = new java.io.ByteArrayOutputStream();
                    output.write(Net.getPacketId(p));
                    p.write(arc.util.io.Writes.get(new java.io.DataOutputStream(output)));
                    if (!java.util.Arrays.equals(firstReply, output.toByteArray()))
                        throw new AssertionError("private reply wire data");
                }
                replies++;
            }
        }
        public void kick(KickReason reason, long duration) {
            events.add(new Event(2, uuid + " " + reason.name() + " " + duration));
            kicks++;
        }
    }

    static String text(DataInputStream in) throws IOException {
        return new String(in.readNBytes(in.readInt()), StandardCharsets.UTF_8);
    }

    static void scenario(DataInputStream in, int index) throws Exception {
        Groups.player.clear();
        var server = Vars.netServer = new NetServer();
        var players = new Player[in.readInt()];
        for (int i = 0; i < players.length; i++) {
            Player p = players[i] = Player.create();
            p.id = in.readInt();
            String uuid = text(in), ip = text(in);
            p.name = text(in);
            p.team(Team.get(in.readInt()));
            p.admin = in.readInt() != 0;
            p.con = new Connection(ip);
            p.con.player = p;
            p.con.uuid = uuid;
            server.admins.updatePlayerJoined(uuid, ip, p.name);
            Groups.player.add(p);
        }
        int steps = in.readInt();
        for (int i = 0; i < steps; i++) {
            var actor = players[in.readInt()];
            active = actor.uuid();
            String command = text(in);
            events.clear();
            switch (command) {
                case "leave" -> Groups.player.remove(players[players.length - 1]);
                case "disable", "enable" -> Config.enableVotekick.set(command.equals("enable"));
                case "expire" -> {
                    var f = NetServer.VoteSession.class.getDeclaredField("task");
                    f.setAccessible(true);
                    ((Timer.Task)f.get(server.currentlyKicking)).run();
                    timeouts++;
                }
                default -> {
                    server.clientCommands.handleMessage(command, actor);
                    commands++;
                }
            }
            int n = in.readInt();
            var expected = new ArrayList<Event>();
            for (int j = 0; j < n; j++) expected.add(new Event(in.readInt(), text(in)));
            boolean pending = in.readInt() != 0;
            if (!events.equals(expected) || (server.currentlyKicking != null) != pending) {
                throw new AssertionError("scenario=" + index + " step=" + i + " " + command +
                    "\nOxide " + expected + " pending=" + pending + "\nJAR " + events +
                    " pending=" + (server.currentlyKicking != null));
            }
        }
    }

    public static void main(String[] args) throws Exception {
        Vars.headless = true;
        Core.app = new arc.mock.MockApplication();
        Core.settings = new Settings();
        Version.init();
        Vars.net = new Network();
        Groups.init();
        firstReply = Files.readAllBytes(Path.of(args[0], "vote-reply.bin"));
        if (NetServer.voteCooldown != 300 || NetServer.voteDuration != 30 || NetServer.kickDuration != 3600)
            throw new AssertionError("vote timings");
        try (var in = new DataInputStream(Files.newInputStream(Path.of(args[0], "votes.bin")))) {
            int count = in.readInt();
            for (int i = 0; i < count; i++) scenario(in, i);
            if (in.read() != -1) throw new AssertionError("trailing data");
            System.out.printf("OK votes build=%s scenarios=%d commands=%d replies=%d broadcasts=%d kicks=%d timeouts=%d%n",
                Version.buildString(), count, commands, replies, broadcasts, kicks, timeouts);
        }
    }
}
