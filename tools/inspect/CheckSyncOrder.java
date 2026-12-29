import java.util.*;
import java.io.*;
import java.nio.file.*;
import arc.util.io.Reads;
import mindustry.content.*;
import arc.util.Time;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.GameState;
import mindustry.core.NetServer;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Administration.Config;
import mindustry.world.Tile;

/** Collect real group entries before decoding any Rust payloads. Only
 * translate IDs. EntityGroup chooses every insertion and removal slot. */
final class CheckSyncOrder {
    final IdentityHashMap<Entityc, Integer> labels = new IdentityHashMap<>();
    final Map<Integer, Player> players = new HashMap<>();

    CheckSyncOrder() {
        Groups.clear();
        Vars.net = CheckReplication.server;
        Vars.state = new GameState();
        Vars.state.rules.unitCap = 2000;
        Vars.state.rules.waves = true; // Match survival and the Crux controller on the other side.
        Vars.state.rules.fog = false;
        Vars.indexer = new BlockIndexer();
        Config.showConnectMessages.set(false);
        Config.motd.set("off");
        Time.delta = 1;
        for (int y = 54; y <= 66; y++) for (int x = 54; x <= 66; x++)
            Vars.world.tiles.set(x, y, new Tile(x, y, 33, 0, 0));
        CheckRespawn.core(Team.sharded, 60, 60, 339);
    }

    void confirm(int slot) {
        var player = Player.create();
        player.name = "replica-" + "a".repeat(slot % 12) + "-" + slot;
        player.id = 1_000_000 + slot;
        player.team(Team.sharded);
        player.con = new CheckPlayerMotion.Local();
        player.con.hasBegunConnecting = true;
        player.con.player = player;
        NetServer.connectConfirm(player);
        if (player.dead() || !player.isAdded()) throw new AssertionError("no ship for " + slot);
        players.put(slot, player);
        labels.put(player, player.id);
        labels.put(player.unit(), 3_500_000 + slot);
    }

    List<Integer> members() {
        var sequence = new ArrayList<Integer>();
        for (Syncc actor : Groups.sync) {
            var id = labels.get(actor);
            if (id == null) throw new AssertionError("unknown actor " + actor);
            sequence.add(id);
        }
        return sequence;
    }

    private final Map<Integer, Entityc> others = new HashMap<>();
    private int steps, packets, records;

    private void register(int id, Entityc actor) {
        actor.add();
        labels.put(actor, id);
        others.put(id, actor);
    }

    private void apply(int op, int slot, int key) {
        switch (op) {
            case 0 -> {
                confirm(slot);
                if (labels.get(players.get(slot).unit()) != key) throw new AssertionError("wrong ship ID");
            }
            case 1 -> NetServer.onDisconnect(players.remove(slot), "fixture");
            case 2 -> {
                var player = players.get(slot);
                var old = player.unit();
                Call.unitDespawn(old);
                player.clearUnit();
                player.checkSpawn();
                if (player.dead() || old == player.unit()) throw new AssertionError("no respawn");
                labels.put(player.unit(), key);
            }
            case 3 -> register(key, UnitTypes.dagger.create(Team.crux));
            case 4, 6, 8, 10, 12 -> others.remove(key).remove();
            case 5 -> {
                var puddle = Puddle.create();
                puddle.tile = Vars.world.tile(62 + slot, 66);
                puddle.liquid = Liquids.water;
                puddle.amount = 5;
                register(key, puddle);
            }
            case 7 -> {
                var fire = Fire.create();
                fire.tile = Vars.world.tile(62 + slot, 66);
                register(key, fire);
            }
            case 9 -> {
                var state = WeatherState.create();
                state.weather = Weathers.rain;
                register(key, state);
            }
            case 11 -> {
                var pod = LaunchPayload.create();
                pod.team(Team.sharded);
                pod.set(320, 408);
                pod.lifetime(120);
                pod.time(119);
                pod.stacks.add(new mindustry.type.ItemStack(Items.copper, 4));
                register(key, pod);
            }
            default -> throw new AssertionError("unknown edit " + op);
        }
    }

    private void compare(DataInputStream in) throws Exception {
        int op = in.readUnsignedByte(), slot = in.readInt(), key = in.readInt();
        apply(op, slot, key);
        String label = "change " + (++steps) + " op=" + op + " slot=" + slot;
        var expected = members();
        CheckReplication.official.clear();
        Vars.netServer.writeEntitySnapshotsAll();
        int count = in.readInt(), next = 0;
        if (CheckReplication.official.size() != count)
            throw new AssertionError(label + " packets Rust=" + count + " Java=" + CheckReplication.official);
        for (int i = 0; i < count; i++) {
            var size = new CheckReplication.Size(in.readUnsignedShort(), in.readUnsignedShort());
            var official = CheckReplication.official.get(i);
            if (!size.equals(official))
                throw new AssertionError(label + " envelope Rust=" + size + " Java=" + official);
            for (int j = 0; j < size.count(); j++) {
                var actor = Groups.sync.index(next);
                checks.add(new Expected(expected.get(next++), actor.classId(), label));
            }
            frames.add(new Frame(size.count(), in.readNBytes(size.bytes())));
        }
        if (next != expected.size()) throw new AssertionError(label + " actors=" + next);
        records += next;
        packets += count;
        savedOrder(in, label);
    }

    record Saved(int id, int type) {}
    private int saves, chunks, differences;

    private List<Saved> readChunks(byte[] bytes, Map<Integer,Integer> ids) throws IOException {
        try (var in = new DataInputStream(new ByteArrayInputStream(bytes))) {
            var sequence = new ArrayList<Saved>();
            for (int count = in.readInt(); count > 0; count--) {
                int length = in.readInt(), type = in.readUnsignedByte(), id = in.readInt();
                if (length < 7) throw new IOException("short body");
                sequence.add(new Saved(ids == null ? id : ids.get(id), type));
                in.skipNBytes(length - 5);
            }
            if (in.available() != 0) throw new IOException("trailing world entities");
            return sequence;
        }
    }

    private void savedOrder(DataInputStream in, String label) throws IOException {
        // Compare class and identity of every slot written by SaveVersion,
        // including LaunchPayload (in Groups.all but absent from Groups.sync).
        var entities = new ByteArrayOutputStream();
        mindustry.io.SaveIO.getSaveWriter().writeWorldEntities(new DataOutputStream(entities));
        var ids = new HashMap<Integer,Integer>();
        for (var e : Groups.all) if (e.serialize()) ids.put(e.id(), labels.get(e));
        for (var u : Groups.unit) ids.put(u.id(), labels.get(u));
        var expected = readChunks(entities.toByteArray(), ids);
        for (String format : List.of("join", "MSAV")) {
            int length = in.readInt();
            if (length == 0 && format.equals("MSAV")) continue;
            var rust = readChunks(in.readNBytes(length), null);
            if (rust.size() != expected.size()) throw new AssertionError(label + " " + format +
                " Rust=" + rust.size() + " JAR=" + expected.size());
            for (int i = 0; i < rust.size(); i++) {
                if (!expected.get(i).equals(rust.get(i)) && ++differences <= 3)
                    System.err.println(label + " " + format + " index=" + i +
                        " Rust=" + rust.get(i) + " JAR=" + expected.get(i));
            }
            if (format.equals("MSAV")) saves++;
            chunks += expected.size();
        }
    }

    record Expected(int id, int type, String label) {}
    record Frame(int count, byte[] payload) {}
    private final Deque<Expected> checks = new ArrayDeque<>();
    private final List<Frame> frames = new ArrayList<>();

    private void decode() throws IOException {
        // A decoded player controller can take over a unit with that ID.
        // Decode only after closing the independent comparison world.
        Groups.clear();
        for (var frame : frames) {
            var body = new DataInputStream(new ByteArrayInputStream(frame.payload()));
            for (int j = 0; j < frame.count(); j++) {
                int id = body.readInt(), type = body.readUnsignedByte();
                var expected = checks.remove();
                if (expected.id() != id || expected.type() != type)
                    throw new AssertionError(expected.label() + " Rust=" + id + "/" + type +
                        " Java=" + expected.id() + "/" + expected.type());
                ((Syncc)EntityMapping.map(type).get()).readSync(Reads.get(body));
            }
            if (body.available() > 0) throw new AssertionError("trailing group bytes");
        }
        if (!checks.isEmpty()) throw new AssertionError("incomplete group trace");
    }

    static void hidden(Path directory) throws Exception {
        var client = Vars.net;
        Vars.netServer = new NetServer();
        Vars.state.rules.unitCap = 10_000;
        var expected = new ArrayList<int[]>();
        var server = new mindustry.net.Net(null) {
            public boolean active() { return true; }
            public boolean server() { return true; }
            public boolean client() { return false; }
            public void send(Object packet, boolean reliable) {}
            public void send(Object packet, Iterable<mindustry.net.NetConnection> connections, boolean reliable) {
                if (reliable || !(packet instanceof HiddenSnapshotCallPacket p))
                    throw new AssertionError("unexpected team snapshot " + packet);
                var nativeBytes = java.nio.ByteBuffer.allocate(41_000);
                CheckReplication.codec.write(nativeBytes, p);
                if (nativeBytes.position() > mindustry.net.ArcNetProvider.clientReadBufferSize)
                    throw new AssertionError("oversized native fog packet " + nativeBytes.position());
                expected.add(p.ids.toArray());
            }
        };
        var viewer = Player.create();
        viewer.con = new CheckPlayerMotion.Local();
        viewer.team(Team.sharded);
        int steps = 0, ids = 0, frames = 0;
        var actors = new ArrayList<Unit>();
        try (var in = new DataInputStream(new BufferedInputStream(
                 Files.newInputStream(directory.resolve("hidden-sync.bin"))))) {
            while (in.available() > 0) {
                Vars.net = server;
                int count = in.readInt(), stage = in.readUnsignedByte();
                if (stage == 0) {
                    Groups.clear();
                    actors.clear();
                    for (int i = 0; i < count; i++) {
                        var unit = UnitTypes.dagger.create(Team.crux);
                        unit.id = count == 8190 && i >= 4095 ?
                            (200_000 - (i - 4095) * 7) << 8 : 200_000 - i * 7;
                        unit.set(1040, 1040);
                        unit.add();
                        actors.add(unit);
                    }
                } else {
                    for (int i = 0; i < count; i += 9) actors.get(i).remove();
                }
                expected.clear();
                Vars.netServer.writeEntitySnapshotsTeam(Team.sharded, arc.struct.Seq.with(viewer));
                Vars.net = client;
                int packets = in.readInt();
                if (expected.size() != packets) throw new AssertionError("hidden frames " + count +
                    " Rust=" + packets + " Java=" + expected.size());
                for (var list : expected) {
                    var bytes = java.nio.ByteBuffer.wrap(in.readNBytes(in.readUnsignedShort()));
                    var packet = (HiddenSnapshotCallPacket)CheckReplication.codec.read(bytes);
                    packet.handled();
                    if (bytes.hasRemaining() || !Arrays.equals(list, packet.ids.toArray()))
                        throw new AssertionError("hidden IDs " + count + " stage " + stage);
                    ids += list.length;
                    frames++;
                }
                steps++;
            }
        }
        Groups.clear();
        if (steps != 20 || frames != 19) throw new AssertionError("missing populations");
        System.out.println("OK hidden groups=" + steps + " packets=" + frames + " ids=" + ids);
    }

    static void changes(Path directory) throws Exception {
        var trace = new CheckSyncOrder();
        try (var in = new DataInputStream(new BufferedInputStream(
                 Files.newInputStream(directory.resolve("sync-order.bin"))))) {
            while (in.available() > 0) trace.compare(in);
        }
        if (trace.steps != 45 || trace.saves != 4 || trace.differences != 0 || !trace.members().isEmpty()) throw new AssertionError("edits=" + trace.steps + " differences=" + trace.differences + "/" + trace.chunks);
        trace.decode();
        trace.imported(directory);
        rejoin(directory);
        System.out.println("OK group changes=" + trace.steps + " packets=" + trace.packets +
            " records=" + trace.records + " saves=" + trace.saves + " chunks=" + trace.chunks);
    }

    // Entity IDs are local to a process. The first loaded ID must survive
    // and each of the three subsequent entities must map back to itself.
    private void imported(Path directory) throws IOException {
        int cases = 0;
        try (var in = new DataInputStream(Files.newInputStream(directory.resolve("entity-ids.bin")))) {
            while (in.available() > 0) {
                var types = new ArrayList<Integer>();
                int seed = 0;
                for (boolean live : new boolean[]{true, false}) {
                    Groups.clear();
                    Groups.updatePooling();
                    for (int y = 12; y <= 13; y++) Vars.world.tiles.set(10, y, new Tile(10, y, 33, 0, 0));
                    byte[] world = in.readNBytes(in.readInt());
                    var bytes = new DataInputStream(new ByteArrayInputStream(world));
                    mindustry.io.SaveIO.getSaveWriter().readWorldEntities(bytes, EntityMapping.idMap,
                        new mindustry.io.SaveReadState(Vars.world.context));
                    var saved = readChunks(world, null);
                    if (bytes.available() != 0 || saved.size() != (live ? 1 : 4))
                        throw new AssertionError("wrong image size");
                    for (var e : saved) {
                        var actor = Groups.sync.getByID(e.id());
                        if (actor == null || actor.classId() != e.type())
                            throw new AssertionError("unresolved entity " + e);
                    }
                    if (live) {
                        seed = saved.get(0).id();
                        var puddle = Puddle.create();
                        puddle.tile = Vars.world.tile(10, 12);
                        puddle.liquid = Liquids.water;
                        puddle.amount = 7;
                        puddle.add();
                        var fire = Fire.create();
                        fire.tile = Vars.world.tile(10, 13);
                        fire.add();
                        var storm = WeatherState.create();
                        storm.weather = Vars.content.weathers().get(1);
                        storm.add();
                        for (var e : Groups.sync) types.add(e.classId());
                    } else if (seed != saved.get(0).id() ||
                               !types.equals(saved.stream().map(Saved::type).toList())) {
                        throw new AssertionError("seed=" + seed + " Rust=" + saved + " Java=" + types);
                    }
                    if (Groups.sync.size() != 4) throw new AssertionError("missing actors");
                    for (var e : Groups.sync) if (Groups.sync.getByID(e.id()) != e)
                        throw new AssertionError("alias " + e.id());
                }
                cases++;
            }
        }
        Groups.clear();
        if (cases != 6) throw new AssertionError("ID cases=" + cases);
        System.out.println("OK imported IDs worlds=" + cases * 2 + " actors=" + cases * 4);
    }

    // The stream has its own IDs, independent of the upstream save.
    // Test both before and after adding the returning players and ships.
    private static void rejoin(Path directory) throws IOException {
        try (var in = new DataInputStream(Files.newInputStream(directory.resolve("hot-ids.bin")))) {
            for (int trial = 0; trial < 2; trial++) {
                Groups.clear();
                Groups.updatePooling();
                var returning = new ArrayList<Entityc>();
                for (int i = 0; i < 4; i++) {
                    Entityc body = i < 2 ? Player.create() : UnitTypes.alpha.create(Team.sharded);
                    body.id(in.readInt());
                    returning.add(body);
                }
                var raw = in.readNBytes(in.readInt());
                var data = new DataInputStream(new ByteArrayInputStream(raw));
                mindustry.io.SaveIO.getSaveWriter().readWorldEntities(data, EntityMapping.idMap,
                    new mindustry.io.SaveReadState(Vars.world.context));
                if (data.available() != 0 || Groups.sync.size() != 3 || Groups.unit.size() != 2)
                    throw new AssertionError("invalid rejoin world");
                var target = Groups.unit.index(0);
                var owner = Groups.unit.index(1);
                for (var actor : returning) actor.add();
                if (Groups.sync.size() != 7) throw new AssertionError("lost occupants");
                for (var actor : Groups.sync) {
                    if (Groups.sync.getByID(actor.id()) != actor) throw new AssertionError("alias after rejoin");
                }
                if (!(owner.controller() instanceof mindustry.ai.types.CommandAI ai) || ai.attackTarget != target ||
                        ai.commandQueue.size != 1 || ai.commandQueue.first() != target)
                    throw new AssertionError("lost target during transfer " + trial);
            }
            if (in.read() != -1) throw new AssertionError("trailing hot ID data");
        } finally {
            Groups.clear();
        }
        System.out.println("OK rejoin worlds=2 actors=14 targets=4");
    }

    static List<Integer> population(int count) {
        var stage = new CheckSyncOrder();
        for (int i = 1; i <= count; i++) stage.confirm(i);
        return stage.members();
    }
}
