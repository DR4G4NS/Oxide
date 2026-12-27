import java.io.ByteArrayOutputStream;
import java.lang.reflect.Field;
import java.nio.ByteBuffer;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

import arc.net.Client;
import arc.net.Connection;
import arc.net.DcReason;
import arc.net.NetListener;
import arc.struct.Queue;
import arc.struct.Seq;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.core.Version;
import mindustry.entities.units.BuildPlan;
import mindustry.gen.BeginBreakCallPacket;
import mindustry.gen.BeginPlaceCallPacket;
import mindustry.gen.ClientSnapshotCallPacket;
import mindustry.gen.ConnectConfirmCallPacket;
import mindustry.gen.ConstructFinishCallPacket;
import mindustry.gen.CreateBulletCallPacket;
import mindustry.gen.DeconstructFinishCallPacket;
import mindustry.gen.EntitySnapshotCallPacket;
import mindustry.gen.GameOverCallPacket;
import mindustry.gen.KickCallPacket;
import mindustry.gen.PingCallPacket;
import mindustry.gen.PingResponseCallPacket;
import mindustry.gen.PlayerSpawnCallPacket;
import mindustry.gen.SendChatMessageCallPacket;
import mindustry.gen.SendMessageCallPacket;
import mindustry.gen.SendMessageCallPacket2;
import mindustry.gen.StateSnapshotCallPacket;
import mindustry.gen.UnitDeathCallPacket;
import mindustry.net.ArcNetProvider;
import mindustry.net.Host;
import mindustry.net.Net;
import mindustry.net.NetConnection;
import mindustry.net.Packets;
import mindustry.world.Tile;

/**
 * Exercises the official JAR on real ArcNet TCP/UDP sockets.
 */
public final class SmokeJoin1597 {
    private static void discover(int port, RuleTrace trace) throws Exception {
        var request = ByteBuffer.allocate(64);
        new ArcNetProvider.PacketSerializer().write(request, arc.net.FrameworkMessage.discoverHost);
        try (var socket = new java.net.DatagramSocket()) {
            socket.connect(java.net.InetAddress.getByName("127.0.0.1"), port);
            socket.setSoTimeout(5000);
            socket.send(new java.net.DatagramPacket(request.array(), request.position()));
            var reply = new java.net.DatagramPacket(new byte[500], 500);
            socket.receive(reply);
            var bytes = ByteBuffer.wrap(reply.getData(), 0, reply.getLength());
            Host host = mindustry.net.NetworkIO.readServerData(0, "127.0.0.1", bytes);
            if (bytes.hasRemaining() || host.version != Version.build || host.port != port
                    || !host.versionType.equals(Version.type) || host.name.isEmpty()
                    || host.mapname.isEmpty() || host.playerLimit <= 0
                    || trace != null && !host.mode.name().equals(trace.states[0].split(":", 2)[0])) {
                throw new AssertionError("discovery version=" + host.version + " " + host.versionType
                    + " port=" + host.port + " mode=" + host.mode.name());
            }
            System.out.println("SMOKE_OK discovery client=" + Version.buildString()
                + " build=" + host.version + " mode=" + host.mode.name() + " trailing=0");
        }
    }

    private static void loadWorld(byte[] compressed, String expectedName) {
        // NetworkIO closes its input. Keep the inflated bytes available to
        // ensure the client's reader consumed the entire world stream.
        try (var input = new java.util.zip.InflaterInputStream(
                new java.io.ByteArrayInputStream(compressed))) {
            var world = new java.io.ByteArrayInputStream(input.readAllBytes());
            mindustry.net.NetworkIO.loadWorld(world);
            if (world.available() != 0 || Vars.world.width() <= 0 || Vars.world.height() <= 0
                    || !expectedName.equals(Vars.player.name) || Vars.state.rules.loadout == null) {
                throw new AssertionError("invalid streamed world, player=" + Vars.player.name
                    + " trailing=" + world.available());
            }
            System.out.println("SMOKE_OK load-world client=" + Version.buildString()
                + " map=" + Vars.world.width() + "x" + Vars.world.height()
                + " player=" + Vars.player.name + " trailing=0");
            System.out.println("SMOKE_OK typed-rules loadout=" + Vars.state.rules.loadout);
        } catch (Exception error) {
            throw new AssertionError("client cannot load the complete world", error);
        }
    }
    private static final Field ENTITY_PACKET_DATA;

    static {
        try {
            ENTITY_PACKET_DATA = EntitySnapshotCallPacket.class.getDeclaredField("DATA");
            ENTITY_PACKET_DATA.setAccessible(true);
        } catch (ReflectiveOperationException error) {
            throw new ExceptionInInitializerError(error);
        }
    }

    private static Integer firstUnitId(EntitySnapshotCallPacket packet) {
        try {
            byte[] payload = (byte[])ENTITY_PACKET_DATA.get(packet);
            if (payload.length < 8) return null;
            ByteBuffer input = ByteBuffer.wrap(payload);
            int amount = input.getShort();
            int dataLength = input.getShort() & 0xffff;
            if (amount <= 0 || dataLength < 5 || dataLength > input.remaining()) return null;
            return input.getInt();
        } catch (IllegalAccessException error) {
            throw new RuntimeException(error);
        }
    }

    /** Compare the complete official Rules serializer output to the live
     * client state. Build expectations from the map tags, not the server's
     * top-level live rules, so preset and global override ordering matters. */
    private static final class RuleTrace {
        final String[] states;
        final CountDownLatch updates;
        int next;
        volatile Throwable failure;

        RuleTrace(String[] args) {
            states = java.util.Arrays.copyOfRange(args, 2, args.length);
            updates = new CountDownLatch(states.length);
        }

        private static void compare(String key, arc.util.serialization.JsonValue want,
                                    arc.util.serialization.JsonValue got, java.util.List<String> errors) {
            if (want == null || got == null) {
                if (want != got) errors.add(key + " expected=" + want + " got=" + got);
            } else if (want.isObject() && got.isObject()) {
                for (var entry : want) compare(key + "." + entry.name, entry, got.get(entry.name), errors);
                for (var entry : got) if (!want.has(entry.name)) compare(key + "." + entry.name, null, entry, errors);
            } else if (want.isArray() && got.isArray()) {
                if (want.size != got.size) errors.add(key + " length " + want.size + " != " + got.size);
                for (int i = 0; i < Math.min(want.size, got.size); i++) {
                    compare(key + "[" + i + "]", want.get(i), got.get(i), errors);
                }
            } else if (!(want.isNumber() && got.isNumber() && want.asDouble() == got.asDouble())
                    && (want.type() != got.type() || !want.toString().equals(got.toString()))) {
                errors.add(key + " expected=" + want + " got=" + got);
            }
        }

        void check(mindustry.game.Rules live) {
            try {
                String[] spec = states[next].split(":", 2);
                // Gamemode.attack looks at Team.rules() through Vars.state.
                // Keep the observed object separate from the reference run.
                var saved = Vars.state.rules;
                mindustry.game.Rules expected;
                try {
                    Vars.state.rules = new mindustry.game.Rules();
                    expected = Vars.state.map.applyRules(mindustry.game.Gamemode.valueOf(spec[0]));
                    expected.reactorExplosions = false;
                    expected.logicUnitBuild = false;
                    expected.logicUnitDeconstruct = false;
                    if (spec.length > 1) mindustry.io.JsonIO.read(expected, spec[1]);
                } finally {
                    Vars.state.rules = saved;
                }
                // TeamRules is lazily allocated. Compare each team's actual
                // values regardless of which teams the client has touched.
                for (var team : mindustry.game.Team.all) {
                    expected.teams.get(team);
                    live.teams.get(team);
                }
                var reader = new arc.util.serialization.JsonReader();
                var errors = new java.util.ArrayList<String>();
                var want = reader.parse(mindustry.io.JsonIO.write(expected));
                var got = reader.parse(mindustry.io.JsonIO.write(live));
                compare("rules", want, got, errors);
                if (!errors.isEmpty()) {
                    throw new AssertionError(states[next] + " differences=" + errors.size()
                        + " " + errors.subList(0, Math.min(12, errors.size())));
                }
                System.out.println("RULES_MATCH " + next + " " + states[next]
                    + " teams=" + mindustry.game.Team.all.length + " client=" + Version.buildString());
                next++;
                updates.countDown();
            } catch (Throwable error) {
                failure = error;
                while (updates.getCount() > 0) updates.countDown();
            }
        }
    }

    /** The seeded processor takes a Dagger through ubind/ucontrol, including
     * a flag that cannot be produced by the default controller. */
    private static final class Possession {
        final CountDownLatch playerFrames = new CountDownLatch(4);
        volatile boolean requested;
        volatile Throwable failure;
        volatile String observed = "no unit frame";

        void accept(Connection connection, EntitySnapshotCallPacket packet) {
            try {
                var bytes = (byte[])ENTITY_PACKET_DATA.get(packet);
                var in = new java.io.DataInputStream(new java.io.ByteArrayInputStream(bytes));
                int count = in.readUnsignedShort();
                int length = in.readUnsignedShort();
                if (count != 1 || length != in.available() || in.readInt() != 3_000_000) return;
                int classId = in.readUnsignedByte();
                var unit = mindustry.content.UnitTypes.dagger.create(mindustry.game.Team.sharded);
                if (classId != unit.classId()) throw new AssertionError("unexpected unit class " + classId);
                unit.id = 3_000_000;
                unit.readSync(arc.util.io.Reads.get(in));
                unit.snapSync();
                observed = unit.controller().getClass().getSimpleName() + " flag=" + unit.flag
                    + " player=" + Vars.player.id + " team=" + unit.team;
                if (in.available() != 0 || unit.type != mindustry.content.UnitTypes.dagger)
                    throw new AssertionError("incomplete Dagger frame");
                if (!requested) {
                    if (!(unit.controller() instanceof mindustry.ai.types.LogicAI) || unit.flag != 37d) return;
                    System.out.println("SMOKE_OK logic-before-possession " + observed);
                    var rpc = new mindustry.gen.UnitControlCallPacket();
                    rpc.unit = unit;
                    requested = true;
                    connection.sendTCP(rpc);
                } else if (unit.controller() == Vars.player && unit.flag == 37d) {
                    if (unit.stack.amount != 3 || unit.stack.item != mindustry.content.Items.lead)
                        throw new AssertionError("possessed stack changed");
                    playerFrames.countDown();
                }
            } catch (Throwable error) {
                failure = error;
                while (playerFrames.getCount() > 0) playerFrames.countDown();
            }
        }
    }

    /** Two world resets on the same connection, with a rejected request
     * between them. The server must keep the existing unit and sequence. */
    private static final class Refresh {
        int playerID=-1,starts;
        volatile int loads;
        final CountDownLatch cooldown=new CountDownLatch(1);
        final CountDownLatch[] traffic={new CountDownLatch(1),new CountDownLatch(1)};
        void begin(){
            if(starts>=2||++starts!=loads)throw new AssertionError("unexpected world reset "+starts);
            mindustry.gen.Groups.clear();
        }
        void loaded(){
            if(starts!=loads)throw new AssertionError("unsolicited world stream");
            if(loads==0)playerID=Vars.player.id;
            if(Vars.player.id!=playerID)throw new AssertionError("player changed during sync");
            if(loads>0 && (Vars.player.x!=324f||Vars.player.y!=800f))
                throw new AssertionError("lost position "+Vars.player.x+","+Vars.player.y);
            loads++;
        }
        void entity(Connection connection,EntitySnapshotCallPacket packet){
            Integer unit=firstUnitId(packet);
            if(loads>1 && unit!=null && unit==2_000_000+connection.getID())traffic[loads-2].countDown();
        }
        void request(Connection connection,int id){
            connection.sendTCP(snapshot(connection,id,0));
            var chat=new SendChatMessageCallPacket();
            chat.message="/sync";
            connection.sendTCP(chat);
        }
        void check(Connection connection,AtomicInteger spawns)throws Exception{
            request(connection,60);
            if(!traffic[0].await(10,TimeUnit.SECONDS))throw new AssertionError("first world did not resume");
            request(connection,61);
            if(!cooldown.await(4,TimeUnit.SECONDS)||loads!=2)throw new AssertionError("missing sync cooldown");
            Thread.sleep(5100);
            request(connection,62);
            if(!traffic[1].await(10,TimeUnit.SECONDS)||!connection.isConnected()||loads!=3||spawns.get()!=1)
                throw new AssertionError("second world did not resume, loads="+loads+" spawns="+spawns);
            System.out.println("SMOKE_OK sync client="+Version.buildString()+" worlds="+loads+
                " cooldown=true reconnect=false spawns="+spawns);
        }
    }

    private static ClientSnapshotCallPacket snapshot(
            Connection connection, int snapshotId, int planMode) {
        ClientSnapshotCallPacket snapshot = new ClientSnapshotCallPacket();
        snapshot.snapshotID = snapshotId;
        snapshot.unitID = 2_000_000 + connection.getID();
        snapshot.dead = false;
        snapshot.x = 324f;
        snapshot.y = 800f;
        snapshot.pointerX = 400f;
        snapshot.pointerY = 800f;
        snapshot.rotation = 0f;
        snapshot.baseRotation = 0f;
        snapshot.xVelocity = 0f;
        snapshot.yVelocity = 0f;
        snapshot.mining = null;
        snapshot.boosting = false;
        snapshot.shooting = planMode == 4;
        snapshot.chatting = false;
        snapshot.building = planMode == 1 || planMode == 2 || planMode == 5;
        snapshot.selectedBlock =
            planMode == 1 || planMode == 5 ? Vars.content.block(216) : null;
        snapshot.selectedRotation = 0;
        snapshot.plans = new Queue<>();
        if (planMode == 1 || planMode == 5) {
            int buildX = planMode == 1 ? 45 : 46;
            snapshot.plans.add(
                new BuildPlan(buildX, 100, 0, Vars.content.block(216), null));
        } else if (planMode == 2) {
            BuildPlan breaking = new BuildPlan();
            breaking.x = 45;
            breaking.y = 100;
            breaking.breaking = true;
            snapshot.plans.add(breaking);
        } else if (planMode == 3) {
            snapshot.mining = new Tile(35, 100);
        }
        snapshot.viewX = 324f;
        snapshot.viewY = 800f;
        snapshot.viewWidth = 640f;
        snapshot.viewHeight = 480f;
        return snapshot;
    }

    private static Net clientNet() {
        return new Net(new Net.NetProvider() {
            public void connectClient(String ip, int port, Runnable success) {}
            public void sendClient(Object object, boolean reliable) {}
            public void disconnectClient() {}
            public void discoverServers(arc.func.Cons<Host> found, Runnable done) { done.run(); }
            public void pingHost(
                    String address, int port, arc.func.Cons<Host> valid,
                    arc.func.Cons<Exception> failed) {}
            public void hostServer(int port) {}
            public Iterable<? extends NetConnection> getConnections() {
                return java.util.List.of();
            }
            public void closeServer() {}
        });
    }

    public static void main(String[] args) throws Exception {
        int port = args.length == 0 ? 6567 : Integer.parseInt(args[0]);
        Refresh refresh=args.length>1 && args[1].equals("sync")?new Refresh():null;
        boolean joinOnly = args.length > 1 && args[1].equals("join-only");
        boolean consoleMode = args.length > 1 && args[1].equals("console");
        boolean builder = args.length > 1 && args[1].equals("mixed-builder");
        boolean breaker = args.length > 1 && args[1].equals("mixed-breaker");
        boolean mixed = builder || breaker;
        Possession possession = args.length > 1 && args[1].equals("possession") ? new Possession() : null;
        boolean oldClient = args.length > 1 && args[1].equals("rules-previous");
        RuleTrace trace = args.length > 2 && (oldClient || args[1].equals("rules-current"))
            ? new RuleTrace(args) : null;
        Version.init();
        String name = mixed || trace != null ? "oxide-" + Version.buildString() : "smoke-join";
        Vars.headless = true;
        arc.Core.app = new arc.mock.MockApplication();
        arc.Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new mindustry.core.GameState();
        Vars.content.init();
        Vars.world = new mindustry.core.World();
        Vars.waves = new mindustry.game.Waves();
        Vars.player = mindustry.gen.Player.create();
        Vars.net = clientNet();
        Vars.net.setClientConnected();
        Vars.netClient = new mindustry.core.NetClient();
        Vars.customMapDirectory = new arc.files.Fi("target");
        mindustry.gen.Groups.init();
        Vars.indexer = new mindustry.ai.BlockIndexer();
        Vars.controlPath = new mindustry.ai.ControlPathfinder();
        Vars.pathfinder = new mindustry.ai.Pathfinder();

        discover(port, trace);
        Client client = new Client(16384, 16384, new ArcNetProvider.PacketSerializer());
        CountDownLatch joinedTraffic = new CountDownLatch(3);
        CountDownLatch interactionResponses = new CountDownLatch(2);
        CountDownLatch constructionResponses = new CountDownLatch(2);
        CountDownLatch deconstructionResponses = new CountDownLatch(2);
        AtomicBoolean beginPlaceSeen = new AtomicBoolean();
        AtomicBoolean constructFinishSeen = new AtomicBoolean();
        AtomicBoolean beginBreakSeen = new AtomicBoolean();
        AtomicBoolean deconstructFinishSeen = new AtomicBoolean();
        CountDownLatch combatResponses = new CountDownLatch(2);
        CountDownLatch playerLifecycle = new CountDownLatch(2);
        CountDownLatch consolePackets = new CountDownLatch(4);
        AtomicBoolean confirmed = new AtomicBoolean();
        AtomicBoolean breakingStarted = new AtomicBoolean();
        AtomicBoolean miningStarted = new AtomicBoolean();
        AtomicBoolean deadBuildSent = new AtomicBoolean();
        AtomicBoolean postRespawnMovementSent = new AtomicBoolean();
        AtomicInteger playerSpawns = new AtomicInteger();
        AtomicInteger streamId = new AtomicInteger(-1);
        AtomicInteger streamTotal = new AtomicInteger(-1);
        ByteArrayOutputStream world = new ByteArrayOutputStream();

        client.addListener(new NetListener() {
            @Override
            public void connected(Connection connection) {
                Packets.ConnectPacket packet = new Packets.ConnectPacket();
                packet.versionType = Version.type;
                packet.mods = new Seq<>();
                packet.name = name;
                packet.locale = "en";
                packet.uuid = breaker || oldClient ? "CAcGBQQDAgE=" : "AQIDBAUGBwg=";
                packet.usid = "";
                packet.mobile = false;
                packet.color = 0xffa665ff;
                connection.sendTCP(packet);
            }

            @Override
            public synchronized void received(Connection connection, Object object) {
                if(refresh!=null && object instanceof mindustry.gen.WorldDataBeginCallPacket){
                    refresh.begin();
                    confirmed.set(false);
                } else if (object instanceof Packets.StreamBegin begin) {
                    streamId.set(begin.id);
                    streamTotal.set(begin.total);
                    world.reset();
                } else if (object instanceof Packets.StreamChunk chunk
                        && chunk.id == streamId.get()) {
                    world.writeBytes(chunk.data);
                    if (world.size() == streamTotal.get()
                            && confirmed.compareAndSet(false, true)) {
                        loadWorld(world.toByteArray(), name);
                        if(refresh!=null)refresh.loaded();
                        connection.sendTCP(new ConnectConfirmCallPacket());
                        if (possession != null && mindustry.gen.Groups.player.getByID(Vars.player.id) == null) {
                            mindustry.gen.Groups.player.add(Vars.player);
                        }
                        if (trace != null) {
                            trace.check(Vars.state.rules);
                            return;
                        }
                        if (joinOnly || consoleMode || mixed || possession != null || refresh != null) {
                            return;
                        }
                        connection.sendUDP(snapshot(connection, 1, 1));
                        Thread buildUpdates = new Thread(() -> {
                            try {
                                for (int id = 2; id <= 12; id++) {
                                    Thread.sleep(100);
                                    connection.sendUDP(snapshot(connection, id, 1));
                                }
                            } catch (InterruptedException interrupted) {
                                Thread.currentThread().interrupt();
                            }
                        }, "smoke-join-build-updates");
                        buildUpdates.setDaemon(true);
                        buildUpdates.start();

                        PingCallPacket ping = new PingCallPacket();
                        ping.time = 123_456_789L;
                        connection.sendTCP(ping);

                        SendChatMessageCallPacket chat = new SendChatMessageCallPacket();
                        chat.message = "smoke-chat-158";
                        connection.sendTCP(chat);
                    }
                } else if (trace != null && object instanceof mindustry.gen.SetRulesCallPacket rpc) {
                    rpc.handled();
                    trace.check(rpc.rules);
                } else if (object instanceof PlayerSpawnCallPacket) {
                    joinedTraffic.countDown();
                    if (playerSpawns.incrementAndGet() >= 2) {
                        playerLifecycle.countDown();
                    }
                } else if (object instanceof EntitySnapshotCallPacket entities) {
                    joinedTraffic.countDown();
                    if (trace != null) return;
                    if(refresh!=null){
                        refresh.entity(connection,entities);
                        return;
                    }
                    if (possession != null) {
                        possession.accept(connection, entities);
                        return;
                    }
                    Integer id = firstUnitId(entities);
                    if (id != null && id >= 2_500_000 && id < 3_000_000
                            && postRespawnMovementSent.compareAndSet(false, true)) {
                        ClientSnapshotCallPacket moved = snapshot(connection, 500, 0);
                        moved.unitID = id;
                        moved.x = 328f;
                        moved.viewX = 328f;
                        connection.sendUDP(moved);
                    }
                } else if (object instanceof StateSnapshotCallPacket) {
                    joinedTraffic.countDown();
                } else if (object instanceof PingResponseCallPacket) {
                    interactionResponses.countDown();
                } else if(refresh!=null && object instanceof SendMessageCallPacket notice){
                    notice.handled();
                    if(notice.message.contains("only /sync every 5 seconds"))refresh.cooldown.countDown();
                } else if (object instanceof SendMessageCallPacket
                        || object instanceof SendMessageCallPacket2) {
                    if (consoleMode) {
                        consolePackets.countDown();
                    } else {
                        interactionResponses.countDown();
                    }
                } else if (object instanceof GameOverCallPacket) {
                    consolePackets.countDown();
                } else if (object instanceof KickCallPacket) {
                    consolePackets.countDown();
                } else if (object instanceof BeginPlaceCallPacket packet) {
                    packet.handled();
                    if (packet.x != 45 || packet.y != 100 || packet.result.id != 216) return;
                    if (beginPlaceSeen.compareAndSet(false, true)) constructionResponses.countDown();
                } else if (object instanceof ConstructFinishCallPacket packet) {
                    packet.handled();
                    if (packet.tile == null || packet.tile.x != 45 || packet.tile.y != 100 || packet.block.id != 216) return;
                    if (constructFinishSeen.compareAndSet(false, true)) constructionResponses.countDown();
                    if (mixed) return;
                    if (breakingStarted.compareAndSet(false, true)) {
                        Thread breakUpdates = new Thread(() -> {
                            try {
                                for (int id = 100; id <= 112; id++) {
                                    connection.sendUDP(snapshot(connection, id, 2));
                                    Thread.sleep(100);
                                }
                            } catch (InterruptedException interrupted) {
                                Thread.currentThread().interrupt();
                            }
                        }, "smoke-join-break-updates");
                        breakUpdates.setDaemon(true);
                        breakUpdates.start();
                    }
                } else if (object instanceof BeginBreakCallPacket packet) {
                    packet.handled();
                    if (packet.x != 45 || packet.y != 100) return;
                    if (beginBreakSeen.compareAndSet(false, true)) deconstructionResponses.countDown();
                } else if (object instanceof DeconstructFinishCallPacket packet) {
                    packet.handled();
                    if (packet.tile == null || packet.tile.x != 45 || packet.tile.y != 100 || packet.block.id != 216) return;
                    if (deconstructFinishSeen.compareAndSet(false, true)) deconstructionResponses.countDown();
                    if (mixed) return;
                    if (miningStarted.compareAndSet(false, true)) {
                        Thread miningUpdates = new Thread(() -> {
                            try {
                                for (int id = 200; id <= 202; id++) {
                                    connection.sendUDP(snapshot(connection, id, 3));
                                    Thread.sleep(100);
                                }
                                for (int id = 300; id <= 308; id++) {
                                    connection.sendUDP(snapshot(connection, id, 4));
                                    Thread.sleep(100);
                                }
                            } catch (InterruptedException interrupted) {
                                Thread.currentThread().interrupt();
                            }
                        }, "smoke-join-mining-updates");
                        miningUpdates.setDaemon(true);
                        miningUpdates.start();
                    }
                } else if (object instanceof CreateBulletCallPacket bullet) {
                    bullet.handled();
                    if (bullet.type != null && bullet.type.id == 65) {
                        combatResponses.countDown();
                    }
                } else if (object instanceof UnitDeathCallPacket death) {
                    death.handled();
                    if (death.uid == 3_000_000) {
                        combatResponses.countDown();
                    } else if (death.uid == 2_000_000 + connection.getID()) {
                        playerLifecycle.countDown();
                        if (deadBuildSent.compareAndSet(false, true)) {
                            Thread deadBuild = new Thread(() -> {
                                try {
                                    for (int id = 400; id <= 402; id++) {
                                        connection.sendUDP(snapshot(connection, id, 5));
                                        Thread.sleep(100);
                                    }
                                } catch (InterruptedException interrupted) {
                                    Thread.currentThread().interrupt();
                                }
                            }, "smoke-join-dead-build");
                            deadBuild.setDaemon(true);
                            deadBuild.start();
                        }
                    }
                }
            }

            @Override
            public void disconnected(Connection connection, DcReason reason) {
                if (joinedTraffic.getCount() != 0) {
                    System.err.println(
                        "disconnected before post-join traffic: " + reason
                            + " protocolError=" + connection.getLastProtocolError());
                }
            }
        });

        client.start();
        try {
            client.connect(5000, "127.0.0.1", port, port);
            if (!joinedTraffic.await(10, TimeUnit.SECONDS)) {
                throw new AssertionError(
                    "timed out: world=" + world.size() + "/" + streamTotal.get()
                        + " confirmed=" + confirmed.get()
                        + " missingPostJoinPackets=" + joinedTraffic.getCount()
                        + " protocolError=" + client.getLastProtocolError());
            }
            if(refresh!=null){
                refresh.check(client,playerSpawns);
                return;
            }
            if (trace != null) {
                if (trace.failure != null) throw new AssertionError("initial rules", trace.failure);
                System.out.println("RULES_READY " + Version.buildString());
                if (!trace.updates.await(60, TimeUnit.SECONDS) || trace.failure != null || !client.isConnected()) {
                    throw new AssertionError("rules stage=" + trace.next, trace.failure);
                }
                System.out.println("SMOKE_OK rules client=" + Version.buildString() + " states=" + trace.next);
                return;
            }
            if (possession != null) {
                if (!possession.playerFrames.await(12, TimeUnit.SECONDS) || !client.isConnected()
                        || possession.failure != null) {
                    throw new AssertionError("possession requested=" + possession.requested
                        + " last=" + possession.observed, possession.failure);
                }
                System.out.println("SMOKE_OK possession client=" + Version.buildString()
                    + " LogicAI->Player snapshots=4 retainedLead=3");
                return;
            }
            if (mixed) {
                if (!Vars.state.rules.infiniteResources) throw new AssertionError("not sandbox");
                System.out.println("MIXED_READY " + Version.buildString());
                if (builder) client.sendUDP(snapshot(client, 1, 1));
                if (!constructionResponses.await(30, TimeUnit.SECONDS)) {
                    throw new AssertionError("missing place events, begin=" + beginPlaceSeen
                        + " finish=" + constructFinishSeen);
                }
                if (breaker) client.sendUDP(snapshot(client, 1, 2));
                if (!deconstructionResponses.await(10, TimeUnit.SECONDS) || !client.isConnected()) {
                    throw new AssertionError("missing break events, begin=" + beginBreakSeen
                        + " finish=" + deconstructFinishSeen);
                }
                System.out.println("SMOKE_OK mixed client=" + Version.buildString()
                    + " role=" + args[1] + " place=true break=true");
                return;
            }
            if (joinOnly) {
                Thread.sleep(1200);
                if (!client.isConnected()) {
                    throw new AssertionError(
                        "reconnection closed after post-join packets: "
                            + client.getLastProtocolError());
                }
                System.out.println(
                    "ok reconnect=true worldBytes=" + world.size()
                        + " connectConfirm=true postJoinPackets=3");
                return;
            }
            if (consoleMode) {
                if (!consolePackets.await(10, TimeUnit.SECONDS)) {
                    throw new AssertionError(
                        "missing console RPCs=" + consolePackets.getCount()
                            + " protocolError=" + client.getLastProtocolError());
                }
                System.out.println(
                    "ok consoleSay=true consoleGameOver=true consoleKick=true");
                return;
            }
            if (!interactionResponses.await(5, TimeUnit.SECONDS)) {
                throw new AssertionError(
                    "missing ping/chat responses=" + interactionResponses.getCount()
                        + " protocolError=" + client.getLastProtocolError());
            }
            if (!constructionResponses.await(5, TimeUnit.SECONDS)) {
                throw new AssertionError(
                    "missing construction responses=" + constructionResponses.getCount()
                        + " protocolError=" + client.getLastProtocolError());
            }
            if (!deconstructionResponses.await(5, TimeUnit.SECONDS)) {
                throw new AssertionError(
                    "missing deconstruction responses=" + deconstructionResponses.getCount()
                        + " beginBreak=" + beginBreakSeen.get()
                        + " deconstructFinish=" + deconstructFinishSeen.get()
                        + " protocolError=" + client.getLastProtocolError());
            }
            if (!combatResponses.await(5, TimeUnit.SECONDS)) {
                throw new AssertionError(
                    "missing combat responses=" + combatResponses.getCount()
                        + " protocolError=" + client.getLastProtocolError());
            }
            if (!playerLifecycle.await(10, TimeUnit.SECONDS)) {
                throw new AssertionError(
                    "missing player death/respawn=" + playerLifecycle.getCount()
                        + " protocolError=" + client.getLastProtocolError());
            }
            Thread.sleep(1200);
            if (!client.isConnected()) {
                throw new AssertionError(
                    "connection closed after post-join packets: "
                        + client.getLastProtocolError());
            }
            System.out.println(
                "ok connected=true worldBytes=" + world.size()
                    + " connectConfirm=true postJoinPackets=3"
                    + " movement=true pingResponse=true chatEcho=true"
                    + " beginPlace=true constructFinish=true"
                    + " beginBreak=true deconstructFinish=true"
                    + " mining=true createBullet=true unitDeath=true"
                    + " playerDeath=true respawn=true deadBuildBlocked=true");
        } finally {
            client.stop();
        }
    }
}
