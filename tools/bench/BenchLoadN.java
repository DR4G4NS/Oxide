import arc.net.Client;
import arc.net.Connection;
import arc.net.DcReason;
import arc.net.NetListener;
import arc.struct.Queue;
import arc.struct.Seq;
import arc.util.serialization.Base64Coder;
import java.io.*;
import java.nio.ByteBuffer;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.*;
import java.util.zip.InflaterInputStream;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.core.*;
import mindustry.entities.units.BuildPlan;
import mindustry.gen.*;
import mindustry.net.*;
import mindustry.world.Build;
import mindustry.world.Tile;

/** Loopback-only clients for bench.py. All clocks use monotonic nanoseconds. */
public final class BenchLoadN {
    static int players, hz, port, warmup, warmupSteps;
    static BenchFlight flight;
    static BenchWaves waves;
    static boolean build;
    static List<Tile> sites;
    static mindustry.world.Block wall;
    static float x, y;
    static volatile long from, to;
    static volatile boolean closing;
    static final AtomicReference<Throwable> error = new AtomicReference<>();
    static final LongAdder rx = new LongAdder(), tx = new LongAdder();
    static final LongAdder unexpected = new LongAdder(), fireballs = new LongAdder();
    static volatile boolean firing;
    static final ConcurrentLinkedQueue<Long> pingMicros = new ConcurrentLinkedQueue<>();
    static final ConcurrentLinkedQueue<Integer> tps = new ConcurrentLinkedQueue<>();

    static boolean sample(long now) {
        return now >= from && now < to;
    }

    enum Traffic {
        entity, state, block, preview, other;

        final LongAdder bytes = new LongAdder();
        final LongAdder packets = new LongAdder();
        final LongAdder decoded = new LongAdder();
        final LongAdder compressed = new LongAdder();

        static Traffic of(Object packet) {
            if (packet instanceof EntitySnapshotCallPacket) return entity;
            if (packet instanceof StateSnapshotCallPacket) return state;
            if (packet instanceof BlockSnapshotCallPacket) return block;
            if (packet instanceof ClientPlanSnapshotReceivedCallPacket) return preview;
            return other;
        }
    }

    /** Count compressed frames as seen by ArcNet, before TCP lengths or IP headers. */
    static final class Meter extends ArcNetProvider.PacketSerializer {
        final boolean observer;

        Meter(int index) {
            observer = index == 0 && waves != null;
        }

        @Override public Object read(ByteBuffer data) {
            int start = data.position();
            Object value = super.read(data);
            if (sample(System.nanoTime())) {
                int length = data.position() - start;
                if (observer && value instanceof UnitEnvDeathCallPacket) {
                    // These units may never reach an EntitySnapshot. The normal
                    // reader resolves unknown references to null, so retain the ID.
                    if (length != 9 || data.get(start+3) != 0 || data.get(start+4) != 2)
                        throw new AssertionError("invalid environmental death");
                    waves.rejected(data.getInt(start+5));
                }
                rx.add(length);
                var group = Traffic.of(value);
                group.bytes.add(length);
                group.packets.increment();
                // Absolute reads leave the next frame untouched. The length
                // field excludes the id, short and compression flag. Arc
                // framework messages have no Mindustry length header.
                if (value instanceof Packet) {
                    int plain = 4 + Short.toUnsignedInt(data.getShort(start+1));
                    if (data.get(start+3) != 0) group.compressed.increment();
                    else if (plain != length) throw new AssertionError("invalid frame accounting");
                    group.decoded.add(plain);
                } else {
                    group.decoded.add(length);
                }
            }
            return value;
        }
        @Override public void write(ByteBuffer data, Object value) {
            int start = data.position();
            super.write(data, value);
            if (sample(System.nanoTime())) tx.add(data.position() - start);
        }
    }

    static void init() {
        Version.init();
        Vars.headless = true;
        arc.Core.app = new arc.mock.MockApplication();
        arc.Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new GameState();
        Vars.content.init();
        Vars.world = new World();
        Vars.waves = new mindustry.game.Waves();
        Vars.player = Player.create();
        Vars.net = new Net(new ArcNetProvider());
        Vars.net.setClientConnected();
        Vars.netClient = new NetClient();
        Vars.customMapDirectory = new arc.files.Fi(".");
        Groups.init();
        Vars.indexer = new mindustry.ai.BlockIndexer();
        Vars.controlPath = new mindustry.ai.ControlPathfinder();
        Vars.pathfinder = new mindustry.ai.Pathfinder();
        Vars.fogControl = new mindustry.game.FogControl();
    }

    // Use one official world reader. Other clients count the entire stream before confirming.
    static void chooseSites(byte[] bytes) throws Exception {
        try (var in = new InflaterInputStream(new ByteArrayInputStream(bytes))) {
            var input = new ByteArrayInputStream(in.readAllBytes());
            NetworkIO.loadWorld(input);
            if (input.available() != 0) throw new IOException("trailing world data");
        }
        if (waves != null) waves.map();
        var team = Vars.player.team();
        var core = Objects.requireNonNull(team.core(), "missing starting core");
        x = core.x;
        y = core.y;
        // Erekir and Serpulo have different build catalogs. Validate the
        // planet and wall alongside the received core and terrain digest.
        wall = Vars.state.rules.planet == mindustry.content.Planets.erekir
            ? Blocks.berylliumWall : Blocks.copperWall;
        sites = new ArrayList<>();
        for (Tile cell : Vars.world.tiles) {
            if (cell.block() == Blocks.air && cell.within(x, y, 144f)
                && Build.validPlace(wall, team, cell.x, cell.y, 0)) sites.add(cell);
        }
        sites.sort(Comparator.comparingDouble(cell -> cell.dst2(x, y)));
        if (build && sites.size() < players) throw new IOException("only " + sites.size() + " buildable cells");
        var terrain = ByteBuffer.allocate(Vars.world.width() * Vars.world.height() * 6);
        int structures = 0, friendly = 0, hostile = 0, updating = 0, synced = 0;
        for (Tile tile : Vars.world.tiles) {
            if (tile.build != null && tile.isCenter()) {
                structures++;
                if (tile.team() == team) friendly++;
                if (tile.team() == Vars.state.rules.waveTeam) hostile++;
                if (tile.block().update) updating++;
                if (tile.block().flags.contains(mindustry.world.meta.BlockFlag.synced)) synced++;
            }
            terrain.putShort(tile.floor().id).putShort(tile.overlay().id).putShort(tile.block().id);
        }
        System.out.printf("BASE %d %d %d %d %d%n", structures, friendly, hostile, updating, synced);
        var hash = java.security.MessageDigest.getInstance("SHA-256").digest(terrain.array());
        System.out.printf("MAP %d %d %d %d %s %s %s %b%n", Vars.world.width(), Vars.world.height(),
            core.tileX(), core.tileY(), HexFormat.of().formatHex(hash), core.block.name, wall.name,
            Vars.state.rules.infiniteResources);
        if (build) {
            System.out.print("SITES");
            for (var cell : sites.subList(0, players)) System.out.print(" " + cell.x + "," + cell.y);
            System.out.println();
        }
    }

    // Packet.handled() in generated classes shares the JAR's static Reads across clients.
    static synchronized void decode(Packet packet) {
        packet.handled();
    }

    // One observer verifies the shooting phase once. A successful UDP
    // send does not prove that the server applied any weapon input.
    static void observe(EntitySnapshotCallPacket packet) throws IOException {
        decode(packet);
        var input = new DataInputStream(new ByteArrayInputStream(packet.data));
        var read = arc.util.io.Reads.get(input);
        for (int i = 0; i < packet.amount; i++) {
            int id = input.readInt(), kind = input.readUnsignedByte();
            var entity = (Syncc)EntityMapping.map(kind).get();
            entity.id(id);
            entity.readSync(read);
            if (waves != null && entity instanceof Unit unit) waves.observe(unit);
            if (build && entity instanceof Unit u && u.team == Vars.player.team() && u.spawnedByCore
                    && u.isShooting && u.aimX == x + 100 && u.aimY == y) {
                firing = true;
                return;
            }
        }
    }

    static final class Bot implements NetListener {
        final int index;
        final Client client;
        final CountDownLatch joined = new CountDownLatch(1);
        final ByteArrayOutputStream world = new ByteArrayOutputStream();
        int stream = -1, total = -1, next;
        long started, joinMicros;
        volatile long lastState, maxGap;
        volatile int states, entities, blocks, places, breaks, shots, replies, pings, enemies;

        Bot(int index) {
            this.index = index;
            client = new Client(16384, ArcNetProvider.clientReadBufferSize, new Meter(index));
            client.addListener(this);
        }

        @Override public void connected(Connection connection) {
            var hello = new Packets.ConnectPacket();
            hello.version = Version.build;
            hello.versionType = "official";
            hello.mods = new Seq<>();
            hello.name = "bench-" + index;
            hello.locale = "en";
            hello.uuid = new String(Base64Coder.encode(ByteBuffer.allocate(8).putLong(0xBEEFCAFE00000001L + index).array()));
            hello.usid = "bench-usid-" + index;
            hello.color = 0xffa665ff;
            connection.sendTCP(hello);
        }

        @Override public void disconnected(Connection connection, DcReason reason) {
            if (!closing) fail(new IOException("client " + index + " disconnected: " + reason));
        }

        void fail(Throwable why) {
            error.compareAndSet(null, why);
            joined.countDown();
        }

        @Override public void received(Connection connection, Object packet) {
            long now = System.nanoTime();
            try {
                if (flight != null) {
                    if (index == 0 && packet instanceof EntitySnapshotCallPacket frame)
                        flight.observe(frame, now);
                    if (packet instanceof SetPositionCallPacket && sample(now)) flight.corrected();
                }
                if (packet instanceof Packets.StreamBegin begin) {
                    if (stream != -1) throw new IOException("unexpected map change");
                    stream = begin.id;
                    total = begin.total;
                } else if (packet instanceof Packets.StreamChunk chunk && chunk.id == stream) {
                    world.writeBytes(chunk.data);
                    if (world.size() == total) {
                        joinMicros = (now - started) / 1000;
                        if (index == 0) chooseSites(world.toByteArray());
                        connection.sendTCP(new ConnectConfirmCallPacket());
                        joined.countDown();
                    }
                } else if (packet instanceof KickCallPacket kick) {
                    decode(kick);
                    throw new IOException("kick " + kick.reason);
                } else if (packet instanceof KickCallPacket2 kick) {
                    decode(kick);
                    throw new IOException("kick " + kick.reason);
                } else if (packet instanceof PingResponseCallPacket ping) {
                    decode(ping);
                    if (sample(ping.time)) {
                        pingMicros.add((now - ping.time) / 1000);
                        replies++;
                    }
                } else if (sample(now)) {
                    if (packet instanceof StateSnapshotCallPacket state) {
                        states++;
                        maxGap = Math.max(maxGap, now - (lastState == 0 ? from : lastState));
                        lastState = now;
                        if (index == 0) {
                            decode(state);
                            if (state.paused || state.gameOver) throw new IOException("inactive simulation");
                            tps.add(Byte.toUnsignedInt(state.tps));
                            enemies = Math.max(enemies, state.enemies);
                            if (waves != null) waves.phase(state.wave);
                        }
                    } else if (packet instanceof EntitySnapshotCallPacket frame) {
                        entities++;
                        if (index == 0 && (waves != null || build && !firing)) observe(frame);
                    } else if (packet instanceof CreateBulletCallPacket shot) {
                        decode(shot);
                        if (shot.type == mindustry.content.Bullets.fireball) fireballs.increment();
                        else unexpected.increment();
                    } else if (index == 0 && waves != null && packet instanceof UnitDestroyCallPacket removal) {
                        decode(removal);
                        waves.removed(removal.uid);
                    } else if (packet instanceof BlockSnapshotCallPacket) blocks++;
                    else if (packet instanceof ConstructFinishCallPacket) places++;
                    else if (packet instanceof DeconstructFinishCallPacket) breaks++;
                }
            } catch (Throwable why) {
                fail(why);
            }
        }

        void send(int step, boolean measured) throws IOException {
            var input = new ClientSnapshotCallPacket();
            input.snapshotID = ++next;
            // The stationary workloads keep the authoritative position on an unmatched unit.
            // Exercise builder/weapon logic without assuming any assignment of IDs.
            input.unitID = -1;
            input.x = input.viewX = x;
            input.y = input.viewY = y;
            input.pointerX = x + 100;
            input.pointerY = y;
            input.viewWidth = 640;
            input.viewHeight = 480;
            input.plans = new Queue<>();
            if (flight != null) flight.move(input, index, step, measured);
            if (build && (measured || step < warmupSteps)) {
                var tile = sites.get(index);
                int phase = step / hz % 4;
                if (phase == 0 || phase == 2) {
                    input.building = true;
                    if (phase == 0) {
                        input.selectedBlock = wall;
                        input.plans.add(new BuildPlan(tile.x, tile.y, 0, input.selectedBlock, null));
                    } else {
                        var plan = new BuildPlan();
                        plan.x = tile.x;
                        plan.y = tile.y;
                        plan.breaking = true;
                        input.plans.add(plan);
                    }
                } else if (phase == 1) {
                    input.shooting = true;
                    if (measured) shots++;
                }
            }
            if (client.sendUDP(input) <= 0) throw new IOException("could not send input " + index);
            if (measured && step % hz == 0) {
                var ping = new PingCallPacket();
                ping.time = System.nanoTime();
                if (client.sendTCP(ping) <= 0) throw new IOException("could not ping " + index);
                pings++;
            }
        }
    }

    static void check() {
        if (error.get() != null) throw new IllegalStateException("connection error", error.get());
    }

    static void until(long deadline) throws InterruptedException {
        long delay;
        while ((delay = deadline - System.nanoTime()) > 0) TimeUnit.NANOSECONDS.sleep(delay);
    }

    static void run(String[] args) throws Exception {
        port = Integer.parseInt(args[0]);
        players = Integer.parseInt(args[1]);
        hz = Integer.parseInt(args[2]);
        warmup = Integer.parseInt(args[3]);
        int seconds = Integer.parseInt(args[4]);
        int ramp = Integer.parseInt(args[5]);
        build = args[6].equals("build");
        if (args[6].equals("waves")) waves = new BenchWaves();
        if (args[6].equals("flight")) flight = new BenchFlight(players);
        // Exercise full cycles during warm-up, including JVM compilation, and
        // leave the same empty cells for the first measured construction.
        warmupSteps = warmup / 4 * 4 * hz;
        init();
        var bots = new ArrayList<Bot>();
        try {
            for (int i = 0; i < players; i++) {
                var bot = new Bot(i);
                bots.add(bot);
                bot.client.start();
                bot.started = System.nanoTime();
                bot.client.connect(10000, "127.0.0.1", port, port);
                if ((i == 0 || i + 1 == players) && !bot.joined.await(30, TimeUnit.SECONDS))
                    throw new IOException("timeout streaming world to player " + i);
                check();
                if (ramp > 0) Thread.sleep(ramp);
            }
            for (Bot bot : bots) {
                if (!bot.joined.await(30, TimeUnit.SECONDS)) throw new IOException("join timeout " + bot.index);
                check();
            }
            System.out.println("JOIN_US " + bots.stream().map(b -> b.joinMicros).toList());
            long start = System.nanoTime(), second = TimeUnit.SECONDS.toNanos(1);
            for (int step = 0; step < warmup * hz; step++) {
                until(start + step * second / hz);
                check();
                for (var bot : bots) bot.send(step, false);
            }
            until(start + warmup * second);
            from = System.nanoTime();
            to = from + seconds * second;
            System.out.println("BENCH_START");
            long maxLate = 0;
            for (int step = 0; step < seconds * hz; step++) {
                long deadline = from + step * second / hz;
                until(deadline);
                check();
                for (var bot : bots) bot.send(step, true);
                maxLate = Math.max(maxLate, System.nanoTime() - deadline);
            }
            until(to);
            System.out.println("BENCH_END");
            // Do not drop a late TCP echo or charge the drain period to CPU/RSS.
            for (int i = 0; i < 20 && pingMicros.size() < players * seconds; i++) Thread.sleep(100);
            check();
            System.out.println("RTT_US " + pingMicros);
            System.out.println("TPS " + tps);
            for (var group : Traffic.values()) {
                System.out.printf("RX %s %d %d %d %d%n", group.name(), group.packets.sum(),
                    group.bytes.sum(), group.decoded.sum(), group.compressed.sum());
            }
            if (flight != null) flight.report();
            if (waves != null) waves.report();
            System.out.printf("WEAPONS %b %d %d%n", firing, unexpected.sum(), fireballs.sum());
            System.out.printf("RESULT %d %d %d %d%n", tx.sum(), rx.sum(), maxLate / 1000, bots.get(0).enemies);
            for (var b : bots) {
                long gap = Math.max(b.maxGap, to - Math.max(from, b.lastState));
                System.out.printf("BOT %d %d %d %d %d %d %d %d %d %d %d %b%n",
                    b.index, b.next - warmup * hz, b.shots, b.pings, b.replies, b.states,
                    b.entities, b.blocks, b.places, b.breaks, gap / 1000, b.client.isConnected());
            }
            check();
        } finally {
            closing = true;
            for (var b : bots) b.client.stop();
        }
    }

    public static void main(String[] args) {
        try {
            run(args);
            System.exit(0);
        } catch (Throwable why) {
            why.printStackTrace();
            System.exit(1);
        }
    }
}
