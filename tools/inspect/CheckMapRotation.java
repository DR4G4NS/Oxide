import arc.Core;
import arc.math.Mathf;
import arc.math.Rand;
import arc.util.Strings;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import java.util.zip.CRC32;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Gamemode;
import mindustry.maps.Map;
import mindustry.maps.Maps;

/** Drive the real Maps catalog and shuffle provider without a statistical test. */
public final class CheckMapRotation {
    // Leave all positions in order, except that the candidate at 'first'
    // swaps places with position zero during the Fisher-Yates shuffle.
    static final class Front extends Rand {
        int first;
        @Override public int nextInt(int bound) {
            return bound == first + 1 ? 0 : bound - 1;
        }
    }

    static String key(Map map) {
        if (map == null) return "";
        String stem = map.file.nameWithoutExtension();
        return map.custom && map.file.parent().name().equals("local") ? "local/" + stem : stem;
    }

    static void require(boolean pass, String context) {
        if (!pass) throw new AssertionError(context);
    }

    static void names(DataInputStream input) throws IOException {
        for (int n = 0; n < 20; n++) {
            String[] queries = { input.readUTF(), input.readUTF(), input.readUTF() };
            String id = input.readUTF();
            Map file = Vars.maps.all().find(m -> id.equals(key(m)));
            require(file != null, id);
            CRC32 crc = new CRC32();
            crc.update(file.file.readBytes());
            require((int)crc.getValue() == input.readInt(), "wrong bytes for " + id);
            for (String query : queries) {
                String text = Strings.stripColors(query).replace('_', ' ');
                Map match = Vars.maps.all().find(m -> text.equalsIgnoreCase(m.plainName().replace('_', ' ')));
                require(match == file, query + " resolved to " + key(match) + ", wanted " + id);
            }
        }
    }

    // Dedicated JARs only. Leave the network protocol and command
    // handlers intact, and capture transport writes without binding a port.
    static void commands(arc.util.CommandHandler console) throws Exception {
        class Peer extends mindustry.net.NetConnection {
            int kicks;
            Peer(boolean ready) {
                super("127.0.0.1");
                hasConnected = ready;
            }
            public void close() {}
            public void send(Object packet, boolean reliable) {
                if (!(packet instanceof mindustry.gen.KickCallPacket2)) return;
                var buffer = java.nio.ByteBuffer.allocate(128);
                CheckRoundState.codec.write(buffer, packet);
                require(reliable && Arrays.equals(Arrays.copyOf(buffer.array(), buffer.position()),
                    new byte[]{66, 0, 1, 0, 10}), "server close frame");
                kicks++;
            }
        }
        var ready = new Peer(true);
        var waiting = new Peer(false);
        int[] closes = {0};
        var bindings = new ArrayList<Integer>();
        var provider = (mindustry.net.Net.NetProvider)java.lang.reflect.Proxy.newProxyInstance(
            CheckMapRotation.class.getClassLoader(), new Class<?>[]{mindustry.net.Net.NetProvider.class},
            (proxy, method, args) -> {
                switch (method.getName()) {
                    case "getConnections": return List.of(ready, waiting);
                    case "hostServer": bindings.add((int)args[0]); return null;
                    case "closeServer": closes[0]++; return null;
                    default:
                        if (method.isDefault())
                            return java.lang.reflect.InvocationHandler.invokeDefault(proxy, method, args);
                        throw new AssertionError(method.getName());
                }
            });
        Vars.net = new mindustry.net.Net(provider);
        Vars.net.host(6567);
        Vars.maps.load();
        console.handleMessage("stop");
        require(Vars.state.isMenu() && !Vars.net.active() && closes[0] == 1 &&
            ready.kicks == 1 && waiting.kicks == 1, "stop and both kick reasons");
        console.handleMessage("config port 7012");
        console.handleMessage("shuffle builtin");
        require(Vars.maps.getShuffleMode() == Maps.ShuffleMode.builtin, "shuffle command");
        console.handleMessage("nextmap [blue]DEBRIS FIELD[]");
        console.handleMessage("host [red]MOLTEN_lake[] survival");
        CheckCampaign.stopPathfinder();
        require(key(Vars.state.map).equals("moltenLake") && Vars.state.isGame(), "host by title");
        console.handleMessage("config port 7013");
        require(bindings.equals(List.of(6567, 7012)), "active port changed " + bindings);
        console.handleMessage("stop");
        Mathf.rand.setSeed(0x4d415053L);
        console.handleMessage("host");
        CheckCampaign.stopPathfinder();
        require(Vars.state.isGame() && !Set.of("moltenLake","veins","glacier","passage").contains(key(Vars.state.map)),
            "random host " + key(Vars.state.map));
        console.handleMessage("shuffle none");
        require(key(Vars.maps.getNextMap(Gamemode.pvp, Vars.state.map)).equals("debrisField"), "pending override");
        require(Vars.maps.getNextMap(Gamemode.pvp, Vars.state.map) == null, "override consumed twice");
        require(bindings.equals(List.of(6567, 7012, 7013)), "new game ports " + bindings);
        console.handleMessage("stop");
        console.handleMessage("host glacier pvp");
        CheckCampaign.stopPathfinder();
        require(Vars.state.rules.pvp && Vars.netServer.isWaitingForPlayers(), "PvP waiting");
        Vars.netServer.update();
        require(Vars.state.isPaused() && Vars.state.isGame(), "PvP automatically paused");
        console.handleMessage("stop");
        require(Vars.state.isMenu() && !Vars.netServer.isWaitingForPlayers(), "stopped PvP");
        console.handleMessage("host maze survival");
        CheckCampaign.stopPathfinder();
        Vars.netServer.update();
        require(!Vars.netServer.isWaitingForPlayers() && Vars.state.isPlaying(), "survival resumed");
        require(bindings.equals(List.of(6567, 7012, 7013, 7013, 7013)), "unchanged port " + bindings);
        System.out.println("OK hosting stop=4 initialKicks=2 host=4 shuffle=2 override=1 pvpResume=1 ports=" + bindings);
    }

    public static void main(String[] args) throws Exception {
        Path root = Path.of(args[0]);
        Version.init();
        Core.files = new arc.mock.MockFiles();
        mindustry.graphics.CacheLayer.init();
        CheckWorldSave.setup(root.resolve("maps"));
        Vars.mods = new mindustry.mod.Mods();
        Vars.maps.load();
        require(Vars.maps.defaultMaps().size == 18 && Vars.maps.customMaps().size == 2,
            "wrong map count " + Vars.maps.all());
        require(Vars.maps.getShuffleMode() == Maps.ShuffleMode.all, "initial shuffle");
        var installed = Vars.maps.all().copy();
        var random = new Front();
        Mathf.rand = random;
        int pools = 0, draws = 0, queued = 0;
        try (var input = new DataInputStream(new BufferedInputStream(Files.newInputStream(root.resolve("rotation.bin"))))) {
            for (int custom = 0; custom <= 2; custom++) {
                Vars.maps.all().clear();
                for (Map m : installed) {
                    if (!m.custom || custom == 2 || (custom == 1 && key(m).equals("local/first"))) {
                        Vars.maps.all().add(m);
                    }
                }
                if (custom == 2) names(input);
                int count = Vars.maps.all().size;
                for (int i = 0; i < (count + 1) * 20; i++) {
                    String id = input.readUTF();
                    Map previous = Vars.maps.all().find(m -> id.equals(key(m)));
                    require(id.equals(key(previous)), "missing previous map " + id);
                    Gamemode mode = Gamemode.valueOf(input.readUTF());
                    Vars.maps.setShuffleMode(Maps.ShuffleMode.valueOf(input.readUTF()));
                    String expected = input.readUTF();
                    Set<String> actual = new TreeSet<>();
                    for (random.first = 0; random.first < count; random.first++) {
                        Map map = Vars.maps.getShuffleMode().next(mode, previous);
                        if (map != null) actual.add(key(map));
                        draws++;
                    }
                    require(expected.equals(String.join(",", actual)),
                        mode + " " + Vars.maps.getShuffleMode() + " after " + id + ": " + expected + " vs " + actual);
                    pools++;
                }
                Vars.maps.setShuffleMode(Maps.ShuffleMode.none);
                var pending = Vars.maps.all().first();
                Vars.maps.setNextMapOverride(pending);
                require(Vars.maps.getShuffleMode().next(Gamemode.survival, pending) == null, "host override");
                require(Vars.maps.getNextMap(Gamemode.pvp, pending) == pending, "lost override");
                require(Vars.maps.getNextMap(Gamemode.pvp, pending) == null, "repeated override");
                queued++;
            }
            require(input.read() == -1, "extra rotation records");
        }
        Vars.netClient = new mindustry.core.NetClient();
        for (String id : List.of("maze", "mudFlats")) {
            Map original = Vars.maps.all().find(m -> key(m).equals(id));
            var file = new arc.files.Fi(root.resolve("rotation-" + id + ".msav").toFile());
            var meta = mindustry.io.SaveIO.getMeta(file);
            require(original.name().equals(meta.tags.get("mapname")), "native title " + id);
            Vars.logic.reset();
            mindustry.io.SaveIO.load(file);
            CheckCampaign.stopPathfinder();
            require(Vars.state.map == original, "native catalog match " + id);
            Vars.logic.reset();
            CheckMapEdits.join(root.resolve("rotation-" + id + ".net"));
            CheckCampaign.stopPathfinder();
            require(original.name().equals(Vars.state.map.name()), "network title " + id);
        }
        System.out.println("OK rotation build=" + Version.buildString() + " maps=20 names=60 pools=" + pools
            + " draws=" + draws + " overrides=" + queued + " saves=2 joins=2");
    }
}
