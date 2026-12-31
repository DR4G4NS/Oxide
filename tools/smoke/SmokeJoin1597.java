import java.io.ByteArrayOutputStream;
import mindustry.gen.Unit;
import mindustry.gen.Player;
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
import mindustry.gen.UpdateGameOverCallPacket;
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
    private static final String HOST = System.getProperty("oxide.smoke.host", "127.0.0.1");
    // ArcNet registration only binds the two transports. The initial
    // world can precede the avatar, so wait for its Player reference.
    private static final CountDownLatch avatarReady = new CountDownLatch(1);
    private static volatile int initialShip = -1;

    private static int avatar() throws InterruptedException {
        if(!avatarReady.await(10, TimeUnit.SECONDS))
            throw new AssertionError("no linked avatar for player "+Vars.player.id);
        return initialShip;
    }

    private static Host discover(int port, RuleTrace trace) throws Exception {
        var request = ByteBuffer.allocate(64);
        new ArcNetProvider.PacketSerializer().write(request, arc.net.FrameworkMessage.discoverHost);
        try (var socket = new java.net.DatagramSocket()) {
            socket.connect(java.net.InetAddress.getByName(HOST), port);
            socket.setSoTimeout(5000);
            socket.send(new java.net.DatagramPacket(request.array(), request.position()));
            var reply = new java.net.DatagramPacket(new byte[500], 500);
            socket.receive(reply);
            var bytes = ByteBuffer.wrap(reply.getData(), 0, reply.getLength());
            Host host = mindustry.net.NetworkIO.readServerData(0, HOST, bytes);
            if (bytes.hasRemaining() || host.version != Version.build || host.port != (short)port
                    || !host.versionType.equals(Version.type) || host.name.isEmpty()
                    || host.mapname.isEmpty() || host.playerLimit <= 0
                    || trace != null && !host.mode.name().equals(trace.states[0].split(":", 2)[0])) {
                throw new AssertionError("discovery version=" + host.version + " " + host.versionType
                    + " port=" + host.port + " mode=" + host.mode.name());
            }
            if (trace != null) {
                String[] spec = trace.states[0].split(":", 2);
                String label = spec.length < 2 ? null
                    : new arc.util.serialization.JsonReader().parse(spec[1]).getString("modeName", null);
                if (!java.util.Objects.equals(label, host.modeName))
                    throw new AssertionError("discovery label expected=" + label + " got=" + host.modeName);
            }
            System.out.println("SMOKE_OK discovery client=" + Version.buildString()
                + " build=" + host.version + " mode=" + host.mode.name() + " trailing=0");
            return host;
        }
    }

    static void checkPlayers(int port, int expected, String phase) {
        try {
            Host host = discover(port, null);
            if (host.players!=expected)
                throw new AssertionError(phase+" roster expected="+expected+" actual="+host.players);
            System.out.println("SMOKE_OK roster client="+Version.buildString()
                +" phase="+phase+" players="+host.players);
        } catch (Exception ex) {
            throw new AssertionError(phase+" discovery", ex);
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
    interface OrderProbe {
        void entity(Entities frame);
        boolean packet(Object packet);
        void run(Client client) throws Exception;
    }

    /** Read complete Syncc batches, including unrelated players, units,
     * weather and puddles. Every record must consume its own wire layout. */
    static final class Entities {
        final java.util.Map<Integer,mindustry.gen.WeatherState> weather = new java.util.HashMap<>();
        final java.util.Map<Integer,mindustry.gen.Fire> fires = new java.util.HashMap<>();
        final java.util.Map<Integer,Unit> units = new java.util.LinkedHashMap<>();
        final java.util.Map<Integer,mindustry.entities.units.UnitController> controllers = new java.util.HashMap<>();
        final java.util.Map<Integer,Player> players = new java.util.LinkedHashMap<>();

        final java.util.Map<Integer,Integer> shipRefs = new java.util.HashMap<>();

        int fragments;
        void append(EntitySnapshotCallPacket packet) {
            fragments++;
            try {
                packet.handled();
                var in = new java.io.DataInputStream(new java.io.ByteArrayInputStream(packet.data));
                var read = arc.util.io.Reads.get(in);
                for (int i = 0; i < packet.amount; i++) {
                    int id = in.readInt();
                    int kind = in.readUnsignedByte();
                    var entity = (mindustry.gen.Syncc)mindustry.gen.EntityMapping.map(kind).get();
                    if (entity instanceof Unit) {
                        // Mounts are read before the type ID. Like NetClient, retain
                        // the initialized unit across frames. Inspect local input as
                        // an observer so prediction cannot suppress the wire fields.
                        var prior = mindustry.gen.Groups.unit.getByID(id);
                        if (prior != null) {
                            if (prior.classId() != kind) throw new AssertionError("changed unit class " + id);
                            entity = prior.isLocal() ? prior.type.create(prior.team) : prior;
                        }
                    }
                    entity.id(id);
                    entity.readSync(read);
                    entity.snapSync();
                    if (entity instanceof Unit unit) {
                        // The next Player.readSync can rebind a registered unit to our
                        // detached observer. Keep TypeIO's actual controller reference.
                        controllers.put(id, unit.controller());
                        if (units.put(id, unit) != null) throw new AssertionError("duplicate unit " + id);
                        // Resolve Player.unit through the same registry as the client.
                        if (unit.spawnedByCore && mindustry.gen.Groups.unit.getByID(id) == null)
                            mindustry.gen.Groups.unit.add(unit);
                    } else if (entity instanceof mindustry.gen.WeatherState front) {
                        if (weather.put(id, front)!=null) throw new AssertionError("duplicate front " + id);
                    } else if (entity instanceof mindustry.gen.Fire fire) {
                        if (fires.put(id, fire)!=null) throw new AssertionError("duplicate fire " + id);
                    } else if (entity instanceof Player player) {
                        if (players.put(id, player) != null) throw new AssertionError("duplicate player " + id);
                        // readUnit resolves immediately. Preserve the original reference
                        // as well when the unit comes later in Groups.sync. The last
                        // fields are the TypeIO unit, x and y on both supported builds.
                        var body = java.nio.ByteBuffer.wrap(packet.data);
                        int ref = packet.data.length - in.available() - 13;
                        if (body.get(ref) == 2) shipRefs.put(id, body.getInt(ref + 1));
                    }
                }
                if (in.available() != 0) throw new AssertionError("trailing sync bytes " + in.available());
            } catch (Exception error) {
                throw new AssertionError("invalid entity snapshot", error);
            }
        }

        Unit ship(Player player) {
            // TypeIO tag 1 identifies a tile. A client's local block
            // proxy can have the same numeric ID as a ship.
            if (player == null || player.unit() == null || player.unit() instanceof mindustry.gen.BlockUnitc)
                return null;
            return units.get(player.unit().id);
        }

        // Groups.sync can put a replacement after its owner. A forward
        // reference is legal once, and only with a matching live controller.
        Unit ownedShip(Player player, boolean first) {
            var ref = shipRefs.get(player.id);
            var body = units.get(ref);
            if (body == null || !(controllers.get(ref) instanceof Player pilot) || pilot.id != player.id ||
                (player.unit() == null ? !first : ship(player) != body))
                throw new AssertionError("invalid ownership player=" + player.id + " unit=" + ref +
                    " controller=" + controllers.get(ref) + " first=" + first);
            return body;
        }
    }

    /** Read the same per-team modules the original client receives while paused. */
    private static final class ResumeTrace {
        final CountDownLatch nativeDone=new CountDownLatch(1);
        final CountDownLatch kicked=new CountDownLatch(1);
        final CountDownLatch done=new CountDownLatch(1);
        volatile Throwable failure;
        int stage;
        int[] opening;
        double tick;
        float timer;
        String pending;
        static final long confirmation = 100_000_000L;

        void loaded(Connection connection){
            try{
                if (pending != null) throw new AssertionError("new stream before confirmation at " + stage);
                int[] stock=null;
                int capacity=0;
                for(var tile:Vars.world.tiles){
                    if(tile.build instanceof mindustry.world.blocks.storage.CoreBlock.CoreBuild core
                        && core.team==mindustry.game.Team.sharded && tile==core.tile){
                        capacity+=core.block.itemCapacity;
                        stock=new int[Vars.content.items().size];
                        for(var item:Vars.content.items())stock[item.id]=core.items.get(item);
                    }
                }
                if(stock==null || capacity<=0 || stock.length!=22)throw new AssertionError("missing core");
                if(stage==0){
                    tick=Vars.state.tick;
                    timer=Vars.state.wavetime;
                    opening=stock;
                    if(java.util.Arrays.stream(opening).sum()<=0 || opening[0]>=capacity)
                        throw new AssertionError("expected starting resources, got "+java.util.Arrays.toString(stock));
                }
                boolean full=stage>0 && stage%2==0;
                // Joins carry a double. SaveVersion.readMeta restores tick via
                // StringMap.getFloat. Check the exact resulting value.
                double expectedTick=stage==0 || stage==8 ? tick : arc.util.Strings.parseFloat(Double.toString(tick));
                if(Vars.state.tick!=expectedTick || Vars.state.wave!=(full?2:1)
                    || Vars.state.wavetime!=(full?Vars.state.rules.waveSpacing:timer))
                    throw new AssertionError("stage="+stage+" wave="+Vars.state.wave+" wait="+Vars.state.wavetime+" tick="+Vars.state.tick+" expected="+expectedTick);
                if(full){
                    for(int amount:stock)if(amount!=capacity)throw new AssertionError("incomplete restored stock "+java.util.Arrays.toString(stock));
                }else if(!java.util.Arrays.equals(opening,stock)){
                    throw new AssertionError("loadout changed "+java.util.Arrays.toString(stock));
                }
                // Reading the world does not mean the server has processed
                // ConnectConfirm. Fence it on the same TCP stream before
                // allowing the console to replace this world again.
                pending = "RESUME_MATCH " + stage + " " + Version.buildString()
                    + " wave=" + Vars.state.wave + " copper=" + stock[0];
                var ping = new PingCallPacket();
                ping.time = confirmation + stage;
                connection.sendTCP(ping);
            }catch(Throwable error){
                failure=error;
                nativeDone.countDown();
                done.countDown();
            }
        }

        void confirmed(long time) {
            if (time != confirmation + stage || pending == null) {
                failure = new AssertionError("unexpected resume reply " + time + " at " + stage);
                nativeDone.countDown();
                done.countDown();
                return;
            }
            System.out.println(pending);
            pending = null;
            if (++stage == 8) nativeDone.countDown();
            if (stage == 9) done.countDown();
        }
    }

    static int[] coreInventory(StateSnapshotCallPacket packet) {
        try {
            var input = new java.io.DataInputStream(new java.io.ByteArrayInputStream(packet.coreData));
            var reads = arc.util.io.Reads.get(input);
            int[] items = null;
            for (int n = input.readUnsignedByte(); n > 0; n--) {
                int team = input.readUnsignedByte();
                var module = new mindustry.world.modules.ItemModule();
                module.read(reads);
                if (team != mindustry.game.Team.sharded.id) continue;
                items = new int[Vars.content.items().size];
                for (var item : Vars.content.items()) items[item.id] = module.get(item);
            }
            if (input.available() != 0 || items == null || items.length != 22) {
                throw new AssertionError("incomplete core data");
            }
            return items;
        } catch (java.io.IOException error) {
            throw new java.io.UncheckedIOException(error);
        }
    }

    private static final class CampaignTrace {
        final boolean restart;
        final CountDownLatch done=new CountDownLatch(1);
        final java.util.Set<String> received=new java.util.HashSet<>();
        volatile int stage;
        int resets;
        boolean pending;
        boolean capture;
        int startTime=-1;
        boolean advanced;

        CampaignTrace(boolean restart){ this.restart=restart; }

        void difficulty(mindustry.game.Rules rules, boolean hard, boolean hidden){
            var team=rules.teams.get(rules.waveTeam);
            if(team.blockHealthMultiplier!=(hard?1.25f:1f) || team.unitHealthMultiplier!=(hard?1.25f:1f)
                || team.unitBuildSpeedMultiplier!=(hard?1.5f:1f) || team.unitCostMultiplier!=(hard?1f/1.5f:1f)
                || rules.objectiveTimerMultiplier!=(hard?0.8f:1f) || rules.hideSpawns!=hidden)
                throw new AssertionError("campaign settings at "+stage+" hard="+hard+" hidden="+hidden);
        }

        void edit(mindustry.gen.SetRulesCallPacket packet){
            packet.handled();
            if(restart || packet.rules.sector==null)return;
            if(stage==1 && packet.rules.objectiveTimerMultiplier==0.8f){
                difficulty(packet.rules,true,false);
                System.out.println("CAMPAIGN_DIFFICULTY "+Version.buildString());
            }else if(stage==2 && packet.rules.hideSpawns){
                difficulty(packet.rules,true,true);
                System.out.println("CAMPAIGN_HIDDEN "+Version.buildString());
            }
        }

        void loaded(){
            var rules=Vars.state.rules;
            var sector=rules.sector;
            String id=sector==null?"none":sector.planet.name+"-"+sector.id;
            String expected=(restart?new String[]{"erekir-10","serpulo-12","serpulo-170"}
                                    :new String[]{"serpulo-170","serpulo-64","erekir-10"})[stage];
            if(!id.equals(expected) || sector.planet!=rules.planet || !rules.coreIncinerates
                || rules.allowEditRules || rules.infiniteResources || rules.worldProcessorPlayerLink)
                throw new AssertionError("campaign world "+stage+" expected="+expected+" actual="+id);
            if(id.startsWith("erekir")){
                if(!rules.fog || !rules.staticFog || rules.waveTeam.id!=3 || !rules.attackMode)
                    throw new AssertionError("Erekir team or fog");
            }else if(rules.waveTeam.id!=2 || rules.fog || (restart && rules.waves!=id.equals("serpulo-12"))){
                throw new AssertionError("Serpulo phase or team");
            }
            if(id.equals("serpulo-12")){
                var core=Vars.world.build(182,362);
                int ruins=0;
                for(var tile:Vars.world.tiles){
                    if(tile.build!=null && tile.isCenter() && tile.team().id==0){
                        if(tile.build.enabled)throw new AssertionError("enabled ruin "+tile);
                        ruins++;
                    }
                }
                if(core==null || core.block!=mindustry.content.Blocks.coreShard || core.team.id!=1 ||
                    ruins!=92 || rules.winWave!=25 || rules.spawns.size!=88 || rules.weather.size!=1 ||
                    rules.weather.first().weather!=mindustry.content.Weathers.sandstorm ||
                    rules.weather.first().minFrequency!=50400f || rules.weather.first().maxDuration!=37800f)
                    throw new AssertionError("numbered sector ruins="+ruins+" bands="+rules.spawns.size);
            }
            boolean progressed=restart||stage>0;
            boolean serpulo=id.startsWith("serpulo");
            difficulty(rules,serpulo && progressed,serpulo && restart);
            for(var effect : Vars.content.statusEffects()){
                if(rules.researched.contains(effect))
                    throw new AssertionError("status in join research "+id+" "+effect);
            }
            for(String key:new String[]{"conveyor","junction","router","frozenForest"}){
                var node=mindustry.content.TechTree.all.find(n->n.content.name.equals(key));
                if(rules.researched.contains(node.content)!=progressed)
                    throw new AssertionError("wrong research on load "+id+" "+key);
            }
            pending=true;
        }
        void state(StateSnapshotCallPacket packet){
            packet.handled();
            if(!restart && !advanced && stage==2 && startTime>=0 && packet.timeData>startTime){
                advanced=true;
                System.out.println("CAMPAIGN_CLOCK "+Version.buildString()+" seconds="+packet.timeData);
            }
            if(!pending)return;
            if((restart || stage==2) && packet.timeData<=0)throw new AssertionError("lost campaign clock");
            if(!restart && stage==1){
                startTime=packet.timeData;
                int[] items=coreInventory(packet);
                if(items[0]!=126 || items[1]!=45 || java.util.Arrays.stream(items).sum()!=171)
                    throw new AssertionError("launch cargo "+java.util.Arrays.toString(items));
                System.out.println("CAMPAIGN_CARGO "+Version.buildString());
            }
            pending=false;
            System.out.println("CAMPAIGN_READY "+stage+" "+Version.buildString());
            stage++;
            if(stage==3)done.countDown();
        }
        void message(Object packet){
            if(packet instanceof mindustry.gen.ResearchedCallPacket p){
                p.handled();
                p.handleClient();
                var content=(mindustry.ctype.UnlockableContent)p.content;
                if(!Vars.state.rules.researched.contains(content)||!received.add(content.name))
                    throw new AssertionError("duplicate or missing notification "+content);
                if(content instanceof mindustry.type.StatusEffect &&
                    received.containsAll(java.util.List.of("unmoving", "invincible")))
                    System.out.println("CAMPAIGN_STATUS "+Version.buildString());
            }else if(packet instanceof mindustry.gen.SectorCaptureCallPacket p){
                p.handled();
                capture=true;
            }else return;
            if(capture && received.containsAll(java.util.List.of("conveyor","junction","router","frozenForest")))
                System.out.println("CAMPAIGN_CAPTURE "+Version.buildString());
        }
    }

    private static final class OperatorTrace {
        final CountDownLatch done = new CountDownLatch(1);
        volatile Throwable failure;
        int stage;
        int capacity;
        int[] original;
        int roleStage;

        boolean traced;

        void request(Connection connection, Packets.AdminAction action, Object params) {
            var request = new mindustry.gen.AdminRequestCallPacket();
            request.other = Vars.player;
            request.action = action;
            request.params = params;
            connection.sendTCP(request);
        }

        void trace(mindustry.gen.TraceInfoCallPacket packet, String uuid) {
            try {
                packet.handled();
                var info = packet.info;
                if (traced || packet.player != Vars.player || !info.uuid.equals(uuid)
                        || !info.ip.equals("127.0.0.1") || !info.locale.equals("en")
                        || info.mobile || info.modded || info.timesJoined != 1 || info.timesKicked != 0
                        || !java.util.Arrays.equals(info.names, new String[]{Vars.player.name})
                        || !java.util.Arrays.equals(info.ips, new String[]{info.ip})) {
                    throw new AssertionError("unexpected trace for " + info.uuid + " joins=" + info.timesJoined);
                }
                traced = true;
                System.out.println("OPERATOR_TRACE " + Version.buildString());
            } catch (Throwable error) {
                failure = error;
                done.countDown();
            }
        }

        void roles(Connection connection, Entities entities) {
            if (roleStage == 3 || failure != null) return;
            try {
                var player = entities.players.get(Vars.player.id);
                if (player == null || entities.ship(player) == null) return;
                if (player.team() != mindustry.game.Team.sharded) throw new AssertionError("unexpected transfer");
                if (player.admin == (roleStage == 1)) {
                    if (roleStage == 1) {
                        // A valid TypeIO object of the wrong kind must leave the
                        // team and connection intact. Exercise both senders.
                        request(connection, Packets.AdminAction.switchTeam, 5);
                    }
                    if (roleStage >= 1) {
                        request(connection, Packets.AdminAction.trace, null);
                        request(connection, Packets.AdminAction.wave, null);
                    }
                    System.out.println("ROLE_MATCH " + roleStage + " admin=" + player.admin);
                    roleStage++;
                }
            } catch (Throwable error) {
                failure = error;
                done.countDown();
            }
        }

        void check(StateSnapshotCallPacket packet) {
            if (done.getCount() == 0) return;
            try {
                packet.handled();
                if (!packet.paused || packet.gameOver) throw new AssertionError("expected a paused game");
                int[] items = coreInventory(packet);
                if (stage == 0) {
                    // Maze has one sharded core, with no connected storage.
                    for (var tile : Vars.world.tiles) {
                        if (tile.build instanceof mindustry.world.blocks.storage.CoreBlock.CoreBuild b
                                && b.team == mindustry.game.Team.sharded && tile == b.tile) {
                            capacity += b.block.itemCapacity;
                        }
                    }
                    original = items;
                    if (capacity <= 0 || packet.wave != 1 || java.util.Arrays.stream(items).allMatch(x -> x == capacity)) {
                        throw new AssertionError("initial wave=" + packet.wave + " capacity=" + capacity);
                    }
                    System.out.println("OPERATOR_READY " + Version.buildString());
                    stage = 1;
                } else if (stage <= 2 && packet.wave == stage + 2) {
                    if (packet.waveTime != Vars.state.rules.waveSpacing || !java.util.Arrays.equals(original, items)) {
                        throw new AssertionError("wave reset=" + packet.waveTime + " core=" + java.util.Arrays.toString(items));
                    }
                    System.out.println((stage == 1 ? "OPERATOR_SKIP " : "OPERATOR_WAVE ") + Version.buildString());
                    stage++;
                } else if (stage == 3 && !java.util.Arrays.equals(original, items)) {
                    if (packet.wave != 4 || java.util.Arrays.stream(items).anyMatch(x -> x != capacity)) {
                        throw new AssertionError("wave=" + packet.wave + " capacity=" + capacity
                            + " core=" + java.util.Arrays.toString(items));
                    }
                    done.countDown();
                }
            } catch (Throwable error) {
                failure = error;
                done.countDown();
            }
        }
    }

    /** Compare the complete official Rules serializer output to the live
     * client state. Build expectations from the map tags, not the server's
     * top-level live rules, so preset and global override ordering matters. */
    private static final class FogTrace extends ArcNetProvider.PacketSerializer {
        final int count;
        final CountDownLatch samples = new CountDownLatch(3);
        volatile int length;
        volatile boolean loaded;

        FogTrace(int count) { this.count = count; }

        @Override public Object read(ByteBuffer data) {
            int start = data.position();
            Object packet = super.read(data);
            if (packet instanceof mindustry.gen.HiddenSnapshotCallPacket) {
                length = data.position() - start;
            }
            return packet;
        }

        void initial() {
            if (!Vars.state.rules.fog) throw new AssertionError("missing fog");
            if (mindustry.gen.Groups.player.getByID(1111111) != null
                || mindustry.gen.Groups.unit.getByID(2111111) != null)
                throw new AssertionError("disconnected visitor still on map");
            for (int i = 0; i < count; i++) {
                if (mindustry.gen.Groups.unit.getByID(200000 - i * 7) != null)
                    throw new AssertionError("hidden enemy in initial world");
            }
            loaded = true;
        }

        void observe(mindustry.gen.HiddenSnapshotCallPacket packet) {
            if (!loaded || samples.getCount() == 0) return;
            packet.handled();
            if (packet.ids.size != count || length < 24000 || length > ArcNetProvider.clientReadBufferSize)
                throw new AssertionError("fog ids=" + packet.ids.size + " length=" + length);
            for (int i = 0; i < count; i++) {
                if (packet.ids.get(i) != 200000 - i * 7)
                    throw new AssertionError("fog order " + i + " got " + packet.ids.get(i));
            }
            samples.countDown();
        }

        void check(Client client) throws Exception {
            if (!samples.await(10, TimeUnit.SECONDS) || !client.isConnected())
                throw new AssertionError("missing fog samples=" + samples.getCount());
            System.out.println("SMOKE_OK fog client=" + Version.buildString() + " hidden=" + count
                + " packets=3 size=" + length);
        }
    }

    private static final class RuleTrace extends ArcNetProvider.PacketSerializer {
        int maxWire, maxPayload;

        @Override public Object read(ByteBuffer data) {
            int start = data.position();
            Object packet = super.read(data);
            if (packet instanceof mindustry.gen.SetRulesCallPacket) {
                maxWire = Math.max(maxWire, data.position() - start);
                maxPayload = Math.max(maxPayload, Short.toUnsignedInt(data.getShort(start + 1)));
            }
            return packet;
        }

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
                if (live.attackMode && live.canGameOver) {
                    int sides = 0;
                    for (var team : Vars.state.teams.getActive()) {
                        if (team.team.id != 0 && team.cores.size > 0) sides++;
                    }
                    if (sides < 2) throw new AssertionError(
                        "Live mode changes need two core teams, found " + sides + " on " + Vars.state.map.name());
                }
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
        final boolean delayed;
        final CountDownLatch settled = new CountDownLatch(6), returned = new CountDownLatch(6);
        volatile boolean requested, releasing, finalPosition;
        volatile int movingFrames;

        Possession(boolean delayed) {
            this.delayed = delayed;
        }

        // Keep sending input across both controller changes. The position of
        // the wrong body or a stale sequence must never reach the Dagger.
        void input(Connection client, int id, boolean core, float x) {
            var order = snapshot(client, id, 0);
            if (!core) order.unitID = 3_000_000;
            order.x = x;
            client.sendUDP(order);
        }

        void handoff(Connection client) throws Exception {
            for (int id=13; id<=60; id++) {
                boolean old = id%7==0;
                input(client,id,old,old?520f:392f+Math.min(id-12,24));
                Thread.sleep(40);
            }
            // The earlier ID still refers to the current body.
            for (int n=0; n<10; n++) input(client,22,false,510f);
            finalPosition=true;
            if (!settled.await(6, TimeUnit.SECONDS) || failure!=null || movingFrames<3)
                throw new AssertionError("orders "+movingFrames+" last="+observed,failure);
            releasing=true;
            client.sendTCP(new mindustry.gen.UnitClearCallPacket());
            Thread.sleep(150);
            for (int id=61; id<=80; id++) {
                input(client,id,false,470f);
                Thread.sleep(40);
            }
            if (!returned.await(6,TimeUnit.SECONDS) || !client.isConnected() || failure!=null)
                throw new AssertionError("return to logic "+observed,failure);
            System.out.println("SMOKE_OK handoff client="+Version.buildString()
                +" LogicAI->Player->LogicAI x=416 retainedLead=3 moving="+movingFrames);
        }

        volatile Throwable failure;
        volatile String observed = "no unit frame";

        void accept(Connection connection, Entities entities) {
            try {
                var unit = entities.units.get(3_000_000);
                if (unit == null) return;
                var expected = mindustry.content.UnitTypes.dagger.create(mindustry.game.Team.sharded);
                if (unit.classId() != expected.classId()) throw new AssertionError("unexpected unit class");
                var controller = entities.controllers.get(unit.id);
                observed = controller.getClass().getSimpleName() + " flag=" + unit.flag
                    + " player=" + Vars.player.id + " team=" + unit.team + " x=" + unit.x;
                if (unit.type != mindustry.content.UnitTypes.dagger)
                    throw new AssertionError("incomplete Dagger frame");
                if (delayed && requested) {
                    if (!(unit.x>=392f && unit.x<=416f && unit.y==800f) || unit.flag!=37d)
                        throw new AssertionError("stale position "+observed);
                    if (unit.stack.amount!=3 || unit.stack.item!=mindustry.content.Items.lead)
                        throw new AssertionError("inventory changed "+observed);
                }
                if (!requested) {
                    if (!(controller instanceof mindustry.ai.types.LogicAI) || unit.flag != 37d) return;
                    System.out.println("SMOKE_OK logic-before-possession " + observed);
                    var rpc = new mindustry.gen.UnitControlCallPacket();
                    rpc.unit = unit;
                    requested = true;
                    if (delayed) {
                        for (int id=1; id<=12; id++) input(connection,id,true,520f);
                    }
                    connection.sendTCP(rpc);
                } else if (controller == Vars.player && unit.flag == 37d) {
                    if (unit.stack.amount != 3 || unit.stack.item != mindustry.content.Items.lead)
                        throw new AssertionError("possessed stack changed");
                    playerFrames.countDown();
                    if (unit.x>392f && unit.x<416f) movingFrames++;
                    if (finalPosition && unit.x==416f) settled.countDown();
                } else if (releasing && controller instanceof mindustry.ai.types.LogicAI
                           && unit.flag==37d && unit.x==416f) {
                    returned.countDown();
                }
            } catch (Throwable error) {
                failure = error;
                for (var latch : new CountDownLatch[]{playerFrames,settled,returned}) {
                    while (latch.getCount()>0) latch.countDown();
                }
            }
        }
    }

    /** Two world resets on the same connection, with a rejected request
     * between them. The server must keep the existing unit and sequence. */
    private static final class Refresh {
        final java.util.Set<Integer> transfers=new java.util.HashSet<>();
        int playerID=-1,starts;
        volatile int loads, notices, welcomes;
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
        void entity(Entities entities) {
            if(loads>1 && entities.units.containsKey(initialShip))traffic[loads-2].countDown();
        }
        void request(Connection connection,int id){
            connection.sendTCP(snapshot(connection,id,0));
            var chat=new SendChatMessageCallPacket();
            chat.message="/sync";
            connection.sendTCP(chat);
        }
        void check(Connection connection,AtomicInteger spawns)throws Exception{
            connection.sendTCP(snapshot(connection,59,0));
            Thread.sleep(80);
            request(connection,60);
            if(!traffic[0].await(10,TimeUnit.SECONDS))throw new AssertionError("first world did not resume");
            request(connection,61);
            if(!cooldown.await(4,TimeUnit.SECONDS)||loads!=2)throw new AssertionError("missing sync cooldown");
            Thread.sleep(5100);
            request(connection,62);
            if(!traffic[1].await(10,TimeUnit.SECONDS)||!connection.isConnected()||loads!=3||spawns.get()!=1)
                throw new AssertionError("second world did not resume, loads="+loads+" spawns="+spawns);
            if(notices!=1 || welcomes!=1)
                throw new AssertionError("sync notices="+notices+" private welcomes="+welcomes);
            System.out.println("SMOKE_OK presence client="+Version.buildString()+" public=1 private=1");
            System.out.println("SMOKE_OK sync client="+Version.buildString()+" worlds="+loads+" streams="+transfers.size()+
                " cooldown=true reconnect=false spawns="+spawns);
        }
    }

    /** Move one real Erekir wall and then ask the server for a fresh map. */
    private static final class Cargo {
        final CountDownLatch built=new CountDownLatch(1), picked=new CountDownLatch(1),
            dropped=new CountDownLatch(1), loaded=new CountDownLatch(1), empty=new CountDownLatch(1),
            verified=new CountDownLatch(1), ready=new CountDownLatch(1);
        volatile Tile from,to,reference;
        final CountDownLatch tower=new CountDownLatch(1), continuous=new CountDownLatch(1);
        final boolean prepare,prebuilt;
        final int[] original;
        volatile float first=Float.NaN,elapsed;
        volatile int id,frames,blocks;

        Cargo(String[] args){
            prepare=args[1].equals("cargo-export");
            prebuilt=args[1].equals("cargo-import");
            original=prebuilt?new int[]{Integer.parseInt(args[2]),Integer.parseInt(args[3]),Integer.parseInt(args[4])}:null;
        }

        void state(StateSnapshotCallPacket state){
            if(!prebuilt || dropped.getCount()!=0 || refresh)return;
            state.handled();
            if(Float.isNaN(first))first=state.waveTime;
            elapsed=first-state.waveTime;
            if(elapsed>361 && blocks>0)continuous.countDown();
        }

        void snapshotBlocks(mindustry.gen.BlockSnapshotCallPacket packet)throws Exception{
            if(!prebuilt || dropped.getCount()!=0 || refresh)return;
            packet.handled();
            var input=new java.io.DataInputStream(new java.io.ByteArrayInputStream(packet.data));
            for(int i=0;i<packet.amount;i++){
                int pos=input.readInt();
                var block=Vars.content.block(input.readShort());
                var build=block.newBuilding().create(block,mindustry.game.Team.sharded);
                build.readSync(arc.util.io.Reads.get(input),build.version());
                if(pos==reference.pos()){
                    if(block!=mindustry.content.Blocks.breach || build.team!=Vars.player.team() || build.health<=0)
                        throw new AssertionError("bad reference turret after carrying a wall");
                    blocks++;
                }
            }
            if(input.available()!=0)throw new AssertionError("trailing cargo batch");
        }
        volatile Throwable failed;
        volatile boolean refresh;
        volatile mindustry.gen.Unit last;

        void entity(Entities entities){
            if(id==0 || refresh)return;
            try{
                var unit=entities.units.get(id);
                if(unit==null)return;
                if(unit.type!=mindustry.content.UnitTypes.evoke || !unit.spawnedByCore || unit.team!=Vars.player.team())
                    throw new AssertionError("unexpected ship "+unit);
                if(mindustry.gen.Groups.unit.getByID(id)==null)mindustry.gen.Groups.unit.add(unit);
                frames++;
                last=unit;
                ready.countDown();
                var hold=(mindustry.gen.Payloadc)unit;
                if(hold.hasPayload()){
                    if(hold.payloads().size!=1 || !(hold.payloads().first() instanceof mindustry.world.blocks.payloads.BuildPayload b)
                        || b.build.block!=mindustry.content.Blocks.berylliumWall || b.build.team!=unit.team
                        || !unit.type.hittable(unit))throw new AssertionError("incorrect carried wall");
                    loaded.countDown();
                }else if(loaded.getCount()==0 && !unit.type.hittable(unit)){
                    empty.countDown();
                }
            }catch(Throwable e){failed=e;}
        }

        void waitFor(CountDownLatch latch,String stage)throws Exception{
            if(!latch.await(latch==continuous?25:10,TimeUnit.SECONDS) || failed!=null)
                throw new AssertionError("cargo stage="+stage+" ship="+last+" frames="+frames+" source="+from+
                    " dest="+to+" ticks="+elapsed+" blocks="+blocks,failed);
        }

        void check(Client client)throws Exception{
            id=avatar();
            waitFor(ready,"spawn");
            var wall=mindustry.content.Blocks.berylliumWall;
            if(prebuilt){
                checkMap(original[0],original[1]);
                from=Vars.world.tile(original[1]);
                to=Vars.world.tile(original[0]);
                reference=Vars.world.tile(original[2]);
                if(reference.block()!=mindustry.content.Blocks.breach)throw new AssertionError("reference missing");
                built.countDown();
            }else for(Tile tile:Vars.world.tiles){
                if(tile.block()!=mindustry.content.Blocks.air || !last.within(tile,30f)
                    || !mindustry.world.Build.validPlace(wall,Vars.player.team(),tile.x,tile.y,0))continue;
                if(from==null)from=tile;
                else{to=tile;break;}
            }
            if(!prebuilt && to!=null && from.pos()>to.pos()){
                Tile swap=from;
                from=to;
                to=swap;
            }
            if(to==null)throw new AssertionError("no adjacent sites "+last+" "+from);
            int seq=0;
            while(seq<40 && built.getCount()>0){
                var start=snapshot(client,++seq,0);
                start.x=start.viewX=last.x;
                start.y=start.viewY=last.y;
                start.selectedBlock=wall;
                start.building=true;
                start.plans.add(new BuildPlan(from.x,from.y,0,wall,null));
                client.sendTCP(start);
                Thread.sleep(80);
            }
            waitFor(built,"construct");
            if(prepare){
                var breach=mindustry.content.Blocks.breach;
                for(Tile tile:Vars.world.tiles){
                    if(!last.within(tile,80f) || last.within(tile,47f) ||
                        !mindustry.world.Build.validPlace(breach,Vars.player.team(),tile.x,tile.y,0))continue;
                    reference=tile;
                    break;
                }
                if(reference==null)throw new AssertionError("no reference turret site");
                for(int tries=0;tries<60 && tower.getCount()>0;tries++){
                    var request=snapshot(client,++seq,0);
                    request.x=request.viewX=last.x;
                    request.y=request.viewY=last.y;
                    request.selectedBlock=breach;
                    request.building=true;
                    request.plans.add(new BuildPlan(reference.x,reference.y,0,breach,null));
                    client.sendTCP(request);
                    Thread.sleep(80);
                }
                waitFor(tower,"reference turret");
            }
            var stop=snapshot(client,++seq,0);
            stop.x=stop.viewX=last.x;
            stop.y=stop.viewY=last.y;
            client.sendTCP(stop);
            var take=new mindustry.gen.RequestBuildPayloadCallPacket();
            take.build=from.build;
            client.sendTCP(take);
            waitFor(picked,"pickup RPC");
            waitFor(loaded,"loaded sync");
            var drop=new mindustry.gen.RequestDropPayloadCallPacket();
            drop.x=to.worldx();
            drop.y=to.worldy();
            client.sendTCP(drop);
            waitFor(dropped,"drop RPC");
            waitFor(empty,"empty sync");
            if(prebuilt){
                waitFor(continuous,"periodic sync");
                checkMap(from.pos(),to.pos());
                System.out.println("SMOKE_OK relocation client="+Version.buildString()+
                    " ticks="+elapsed+" snapshots="+blocks+" predicted=true");
            }
            refresh=true;
            var message=new SendChatMessageCallPacket();
            message.message="/sync";
            client.sendTCP(message);
            waitFor(verified,"world replay");
            if(!client.isConnected())throw new AssertionError("lost connection after drop");
            System.out.println("SMOKE_OK cargo client="+Version.buildString()+" unit="+last.type.name+" wall="+wall.name
                +" from="+from.pos()+" to="+to.pos()+" frames="+frames+" replay=verified");
        }

        static void checkMap(int from,int to){
            var source=Vars.world.tile(from);
            var target=Vars.world.tile(to);
            if(source.block()!=mindustry.content.Blocks.air || source.build!=null
                || target.block()!=mindustry.content.Blocks.berylliumWall
                || target.build==null || target.build.team!=Vars.player.team())
                throw new AssertionError("transferred "+source+" -> "+target);
        }
        void replay(){
            if(!refresh)return;
            try{checkMap(from.pos(),to.pos());}
            catch(Throwable e){failed=e;}
            verified.countDown();
        }
    }

    /** Hold each mining order without sending more movement snapshots. */
    private static final class Mining {
        final CountDownLatch cargo=new CountDownLatch(1), deposits=new CountDownLatch(3);
        final CountDownLatch spawned=new CountDownLatch(1), corrected=new CountDownLatch(1);
        final CountDownLatch continuous=new CountDownLatch(1);
        volatile float first=Float.NaN, elapsed, correctionDistance;
        volatile float emptyAt=Float.NaN;
        volatile int emptyBlocks, emptySamples;
        volatile boolean dropping;
        volatile float originX, originY, speed, x, y;
        volatile int blocks;
        int sequence;

        void correction(mindustry.gen.SetPositionCallPacket packet) {
            packet.handled();
            if(corrected.getCount()==0)return;
            correctionDistance=arc.math.Mathf.dst(originX,originY,packet.x,packet.y);
            corrected.countDown();
        }

        void block(mindustry.gen.BlockSnapshotCallPacket packet) {
            packet.handled();
            var data=java.nio.ByteBuffer.wrap(packet.data);
            if(packet.amount!=1 || data.getInt()!=((71<<16)|102) || data.getShort()!=346)
                throw new AssertionError("missing periodic vault");
            blocks++;
        }

        void state(StateSnapshotCallPacket packet) {
            packet.handled();
            if(Float.isNaN(first))first=packet.waveTime;
            elapsed=first-packet.waveTime;
        }

        void travel(Client client,Tile goal)throws Exception {
            for(int step=0; step<120; step++){
                if(arc.math.Mathf.within(x,y,goal.worldx(),goal.worldy(),0.01f))return;
                var move=snapshot(client,++sequence,0);
                move.x=move.viewX=goal.worldx();
                move.y=move.viewY=goal.worldy();
                client.sendTCP(move);
                Thread.sleep(65);
            }
            throw new AssertionError("unreached ore "+goal+" from "+x+","+y);
        }
        volatile Tile far, near;
        volatile int unitId, high;
        volatile Throwable failure;
        volatile String last="waiting for a unit";
        volatile mindustry.world.blocks.storage.CoreBlock.CoreBuild core;

        void entity(Entities entities) {
            try{
                var u=entities.units.get(initialShip);
                if (u == null) {
                    last = "looking for " + unitId + " in " + entities.units.keySet();
                    return;
                }
                x=u.x;
                y=u.y;
                if(spawned.getCount()!=0){
                    originX=x;
                    originY=y;
                    speed=u.type.speed;
                    spawned.countDown();
                }
                if(far==null)return;
                last=u.type+" pos="+u.x+","+u.y+" tile="+u.mineTile+" stack="+u.stack;
                if(dropping){
                    if(Float.isNaN(emptyAt)){
                        if(u.mineTile!=null || u.stack.amount!=0 || Float.isNaN(first))return;
                        emptyAt=elapsed;
                        emptyBlocks=blocks;
                    }
                    if(u.mineTile!=null || u.stack.amount!=0 || u.stack.item!=far.drop()
                        || u.senseObject(mindustry.logic.LAccess.firstItem)!=null
                        || u.sense(far.drop())!=0 || !Double.isNaN(u.sense(mindustry.content.Items.copper)))
                        throw new AssertionError("empty stack lost type "+last);
                    emptySamples++;
                    if(elapsed-emptyAt>360 && blocks>emptyBlocks && emptySamples>=3)continuous.countDown();
                    return;
                }
                if(cargo.getCount()==0)return;
                if(u.mineTile==far && u.stack.item==far.drop()){
                    high=Math.max(high,u.stack.amount);
                    if(high>=3)cargo.countDown();
                }
            }catch(Throwable error){
                failure=error;
                cargo.countDown();
                continuous.countDown();
            }
        }

        void transfer(mindustry.gen.TransferItemToCallPacket rpc){
            if(near==null)return;
            rpc.handled();
            if(rpc.unit!=null && rpc.unit.id==unitId && rpc.item==near.drop() && rpc.amount==1
                && Math.abs(rpc.x-near.worldx())<=4f && Math.abs(rpc.y-near.worldy())<=4f && rpc.build==core)
                deposits.countDown();
        }

        void check(Client client)throws Exception {
            unitId=avatar();
            for(var tile:Vars.world.tiles){
                if(tile.build instanceof mindustry.world.blocks.storage.CoreBlock.CoreBuild b
                    && b.team==Vars.player.team()){core=b;break;}
            }
            if(core==null)throw new AssertionError("no core in streamed world");
            Tile closest=null, distant=null;
            for(var t:Vars.world.tiles){
                if(t.block()!=mindustry.content.Blocks.air || t.drop()==null || t.drop().hardness>1)continue;
                float d=core.dst(t.worldx(),t.worldy());
                if(d<210f && (closest==null || d<core.dst(closest.worldx(),closest.worldy())))closest=t;
                if(d>265f && d<470f && distant==null && t.drop()!=mindustry.content.Items.copper)distant=t;
            }
            if(closest==null || distant==null)throw new AssertionError("ore pair "+closest+"/"+distant);
            if(!spawned.await(3,TimeUnit.SECONDS))throw new AssertionError("missing ship");
            // Even after loading and waiting, the first request has just 16 ms of movement.
            Thread.sleep(600);
            var jump=snapshot(client,++sequence,0);
            jump.x=jump.viewX=distant.worldx();
            jump.y=jump.viewY=distant.worldy();
            client.sendTCP(jump);
            if(!corrected.await(3,TimeUnit.SECONDS) || !(correctionDistance>0f
                && correctionDistance<=speed*0.016f*60f*1.1f+0.001f))
                throw new AssertionError("first position correction="+correctionDistance+" speed="+speed);
            travel(client,distant);
            far=distant;
            var order=snapshot(client,++sequence,0);
            order.mining=far;
            order.x=order.viewX=far.worldx();
            order.y=order.viewY=far.worldy();
            client.sendUDP(order);
            if(!cargo.await(12,TimeUnit.SECONDS) || failure!=null)
                throw new AssertionError("missing ore in transit: "+last,failure);
            travel(client,closest);
            near=closest;
            var offload=snapshot(client,++sequence,0);
            offload.mining=near;
            offload.x=offload.viewX=near.worldx();
            offload.y=offload.viewY=near.worldy();
            client.sendUDP(offload);
            if(!deposits.await(12,TimeUnit.SECONDS))throw new AssertionError("missing core transfers="+deposits.getCount());
            var stop=snapshot(client,++sequence,0);
            stop.x=stop.viewX=near.worldx();
            stop.y=stop.viewY=near.worldy();
            stop.mining=null;
            client.sendTCP(stop);
            dropping=true;
            var drop=new mindustry.gen.DropItemCallPacket();
            drop.angle=35f;
            client.sendTCP(drop);
            if(!continuous.await(15,TimeUnit.SECONDS) || failure!=null)
                throw new AssertionError("after drop ticks="+(elapsed-emptyAt)+" blocks="+(blocks-emptyBlocks)+" "+last,failure);
            System.out.println("SMOKE_OK emptyStack client="+Version.buildString()+" item="+far.drop()
                +" ticks="+(elapsed-emptyAt)+" blocks="+(blocks-emptyBlocks)+" samples="+emptySamples);
            System.out.println("SMOKE_OK motion client="+Version.buildString()+" correction="+correctionDistance
                +" ticks="+elapsed+" blocks="+blocks+" packets="+sequence);
            System.out.println("SMOKE_OK mining client="+Version.buildString()+" orders=2 cargo="+high
                +" coreTransfers=3 far="+far.drop()+" near="+near.drop());
        }
    }

    /** Observe the two vaults and drivers on the normal six-second cadence.
     * Sources lack BlockFlag.synced and require separate requests. */
    private static final class RouterTrace {
        final CountDownLatch done = new CountDownLatch(1);
        float first = Float.NaN, elapsed;
        int prior = -1, samples, north, south, rate, sent, delivered, sources, disposal;
        int splitPairs;
        boolean upper, lower;
        static final int conduit = 104 << 16 | 122, sink = 105 << 16 | 122, beam = 124 << 16 | 122;
        static final int unloader = 112 << 16 | 122, outlet = 110 << 16 | 122;
        static final int direct = 36 << 16 | 100, linked = 46 << 16 | 101;
        static final int factory = 104 << 16 | 110, upgrade = 110 << 16 | 110;
        static final int dryTank = 117 << 16 | 91, logicVault = 118 << 16 | 98;
        static final int bank = 116 << 16 | 88, board = 116 << 16 | 93, half = 115 << 16 | 93;
        static final int heater = 115 << 16 | 83, landing = 107 << 16 | 83;
        static final int gun = 145 << 16 | 100;
        static final int accelerator = 231 << 16 | 88;
        static final int laser = 174 << 16 | 123, oldEnd = 198 << 16 | 123, newEnd = 222 << 16 | 123;
        int capacity, panelWidth;
        boolean linkedLaser;
        int laserReplay, edits;
        static final int belt = 185 << 16 | 150, peerBelt = 186 << 16 | 150;
        boolean sentTurn, rotated;
        static final int receiverLane = 189 << 16 | 155, passenger = 3_000_100;
        Unit waiting;
        float admittedAt = Float.NaN;
        static final int editNode = 180 << 16 | 140, editBattery = 185 << 16 | 140;
        static final int barrier = 164 << 16 | 100, scanner = 166 << 16 | 102;
        int percent, repaired, operating, active, stock, progress, production, salvage, shipped, poweredStations, shipyard, rebuilt;
        float radarHealth, wallHealth;
        static final int[] modules = {conduit, sink, beam, unloader, outlet, direct, linked, factory, upgrade, dryTank, bank, board, half, heater, landing, gun, barrier, scanner, accelerator, laser, oldEnd, newEnd, editNode, editBattery, belt, peerBelt, receiverLane};
        int mirrored, energy, temperature, arrivals, landed;
        float charge;
        float filled;
        int orderReplies, plans;
        int logicSamples, firstReading = -1, lastReading, copper;
        boolean logicVerified;

        static int command(mindustry.gen.Building building) {
            var value = building instanceof mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild f ?
                f.command : ((mindustry.world.blocks.units.Reconstructor.ReconstructorBuild)building).command;
            return value == null ? -1 : value.id;
        }
        float ruleAt = Float.NaN;
        static final int completeFlow = (1 << modules.length) - 1;
        int flow;
        float residual;
        static final int[] inlets = {(84 << 16) | 122, (90 << 16) | 122, (97 << 16) | 122};
        float requestedAt = Float.NEGATIVE_INFINITY;
        boolean periodic;
        Throwable failure;
        static final int own = (88 << 16) | 115, foreign = (92 << 16) | 115;
        final boolean requester;
        int corrections;
        float correctedAt = Float.NaN;
        boolean switchChecked;

        RouterTrace(boolean requester) { this.requester = requester; }

        void laserState(int pos, mindustry.gen.Building build, boolean replaced) {
            int target = replaced ? newEnd : oldEnd;
            int[] expected = pos == laser ? new int[]{target} : pos == target ? new int[]{laser} : new int[0];
            if (build.block.id != 319 || !java.util.Arrays.equals(build.power.links.toArray(), expected))
                throw new AssertionError("BeamLink at " + pos + " got " + build.power.links + " expected "
                    + java.util.Arrays.toString(expected));
        }

        void admit(mindustry.gen.UnitBuildingControlSelectCallPacket packet) {
            try {
                if (waiting == null || !Float.isNaN(admittedAt))
                    throw new AssertionError("absent or duplicate passenger");
                waiting.add();
                packet.handled();
                if (packet.unit != waiting || packet.build.pos() != receiverLane)
                    throw new AssertionError("wrong payEnter selection");
                packet.handleClient();
                if (waiting.isAdded() || !(packet.build.getPayload() instanceof mindustry.world.blocks.payloads.UnitPayload cargo)
                        || cargo.unit != waiting) throw new AssertionError("lost predicted passenger");
                admittedAt = elapsed;
            } catch (Throwable error) {
                failure = error;
                done.countDown();
            }
        }

        void rotate(mindustry.gen.RotateBlockCallPacket packet) {
            try {
                packet.handled();
                if (rotated || requester != sentTurn || !packet.direction || packet.build.pos() != belt
                        || packet.build.rotation != 0)
                    throw new AssertionError("unexpected rotation");
                packet.handleClient();
                if (packet.build.rotation != 1 || Vars.world.build(peerBelt).rotation != 0)
                    throw new AssertionError("incorrect local turn");
                rotated = true;
                if (!Float.isNaN(correctedAt)) correctedAt = elapsed;
            } catch (Throwable error) {
                failure = error;
                done.countDown();
            }
        }

        void edit(mindustry.gen.SetTileCallPacket packet) {
            try {
                packet.handled();
                int pos = packet.tile.pos();
                if (pos != editNode && pos != editBattery) return;
                if (++edits > 2 || pos != (edits == 1 ? editNode : editBattery)
                        || packet.block.id != (edits == 1 ? 302 : 306)
                        || packet.team.id != 1 || packet.rotation != 0)
                    throw new AssertionError("unexpected setblock " + packet.block + " " + pos);
                packet.handleClient();
                if (Vars.world.build(pos).power.links.size != 0)
                    throw new AssertionError("unexpected automatic link");
                if (!Float.isNaN(correctedAt)) correctedAt = elapsed;
            } catch (Throwable error) {
                failure = error;
                done.countDown();
            }
        }

        void reconciled() {
            if (corrections == 1 && orderReplies == 1 && plans == 3 && linkedLaser) correctedAt = elapsed;
        }

        void plan(mindustry.gen.Building building, Object value) {
            var expected = plans < 2 ? mindustry.content.UnitTypes.mono : mindustry.content.UnitTypes.mega;
            if (plans >= 3 || value != expected || command(building) != 4
                    || !Integer.valueOf(plans < 2 ? 1 : -1).equals(building.config()))
                throw new AssertionError("factory plan " + plans + " value=" + value
                    + " index=" + building.config() + " command=" + command(building));
            plans++;
            reconciled();
        }

        void laserChanged() {
            for (int pos : new int[]{laser, oldEnd, newEnd}) laserState(pos, Vars.world.build(pos), true);
            linkedLaser = true;
            reconciled();
        }

        void predict(arc.net.Connection connection) {
            for (int pos : new int[]{laser, oldEnd, newEnd}) laserState(pos, Vars.world.build(pos), false);
            if (Vars.state.rules.buildSpeedMultiplier != 0.25f)
                throw new AssertionError("mixed survival construction rate");
            if (Vars.state.rules.allowCoreUnloaders != requester)
                throw new AssertionError("initial unloader permission");
            if (Vars.world.build(landing).items.any() || Vars.world.build(landing).liquids.currentAmount() != 0)
                throw new AssertionError("shipment before switch");
            if (Vars.world.build(heater).enabled ||
                    Vars.world.build(logicVault).items.get(mindustry.content.Items.thorium) != 0)
                throw new AssertionError("thermal network active before switch");
            if (Vars.world.build(bank).power.status != 0 ||
                    Vars.world.build(logicVault).items.get(mindustry.content.Items.graphite) != 0)
                throw new AssertionError("battery charged before coal");
            if (Vars.world.build(dryTank).liquids.get(mindustry.content.Liquids.water) != 0 ||
                    Vars.world.build(logicVault).items.get(mindustry.content.Items.silicon) != 0)
                throw new AssertionError("line started before switch");
            if (requester) ruleAt = 0;
            for (int pos : new int[]{direct, linked}) {
                var receiver = Vars.world.build(pos);
                if (receiver == null || receiver.block.id != 266 || receiver.enabled || receiver.items.any())
                    throw new AssertionError("initial receiver at " + pos);
            }
            for (int pos : new int[]{factory, upgrade}) {
                var building = Vars.world.build(pos);
                if (command(building) != 7 || building.team.id != (pos == factory ? 1 : 2))
                    throw new AssertionError("initial command at " + pos);
                if (!requester) continue;
                var packet = new mindustry.gen.TileConfigCallPacket();
                packet.build = building;
                packet.value = mindustry.ai.UnitCommand.mineCommand;
                connection.sendTCP(packet);
                building.configured(null, packet.value);
                if (command(building) != 4) throw new AssertionError("command prediction at " + pos);
            }
            if (requester) {
                // The second Mono is a repeat. Mega cannot be built here
                // but does accept the existing mine order.
                var building = Vars.world.build(factory);
                for (var unit : new mindustry.type.UnitType[]{
                        mindustry.content.UnitTypes.mono, mindustry.content.UnitTypes.mono,
                        mindustry.content.UnitTypes.mega}) {
                    var packet = new mindustry.gen.TileConfigCallPacket();
                    packet.build = building;
                    packet.value = unit;
                    connection.sendTCP(packet);
                    building.configured(null, unit);
                    plan(building, unit);
                }
            }
            for (int pos : new int[]{own, foreign}) {
                var building = Vars.world.build(pos);
                if (building == null || building.block.id != 431 || !building.enabled ||
                        building.team.id != (pos == own ? 1 : 2))
                    throw new AssertionError("initial switch at " + pos);
                if (!requester) continue;
                var packet = new mindustry.gen.TileConfigCallPacket();
                packet.build = building;
                packet.value = false;
                connection.sendTCP(packet);
                building.configured(null, false);
                if (building.enabled) throw new AssertionError("prediction was not applied");
            }
        }

        void rules(mindustry.gen.SetRulesCallPacket packet) {
            packet.handled();
            if (requester || !packet.rules.allowCoreUnloaders || !Float.isNaN(ruleAt)) {
                failure = new AssertionError("unexpected unloader rule update");
                done.countDown();
                return;
            }
            ruleAt = elapsed;
        }

        void correction(mindustry.gen.TileConfigCallPacket packet) {
            try {
                packet.handled();
                if (packet.build != null && (packet.build.pos() == editNode || packet.build.pos() == editBattery))
                    throw new AssertionError("unexpected config after setblock");
                if (packet.build != null && (packet.build.pos() == laser || packet.build.pos() == oldEnd)) {
                    int pos = packet.build.pos();
                    if (laserReplay != 3) {
                        int bit = pos == laser ? 1 : 2;
                        if ((laserReplay & bit) != 0 || !(packet.value instanceof arc.math.geom.Point2[] links)
                            || links.length != 1 || links[0].x != (pos == laser ? 24 : -24) || links[0].y != 0)
                            throw new AssertionError("BeamLink join replay " + packet.value);
                        packet.handleClient();
                        laserState(pos, packet.build, false);
                        laserReplay |= bit;
                    } else {
                        if (requester || linkedLaser || pos != laser) throw new AssertionError("unexpected BeamLink echo");
                        packet.handleClient();
                        laserChanged();
                    }
                    return;
                }
                if (packet.build != null && (packet.build.pos() == factory || packet.build.pos() == upgrade)) {
                    if (packet.value instanceof mindustry.type.UnitType && packet.build.pos() == factory) {
                        if (requester || orderReplies != 1) throw new AssertionError("unexpected plan echo");
                        packet.handleClient();
                        plan(packet.build, packet.value);
                        return;
                    }
                    if (++orderReplies != 1 || packet.build.pos() != (requester ? upgrade : factory)
                            || packet.value != Vars.content.unitCommand(requester ? 7 : 4))
                        throw new AssertionError("unexpected unit command correction " + packet.value);
                    packet.handleClient();
                    if (command(Vars.world.build(factory)) != 4 || command(Vars.world.build(upgrade)) != 7)
                        throw new AssertionError("unit command predictions did not converge");
                    reconciled();
                    return;
                }
                if (packet.build == null || packet.build.pos() != own && packet.build.pos() != foreign) return;
                if (++corrections != 1 || packet.build.pos() != (requester ? foreign : own)
                        || !Boolean.valueOf(requester).equals(packet.value))
                    throw new AssertionError("wrong switch reply or duplicate");
                packet.handleClient();
                if (Vars.world.build(own).enabled || !Vars.world.build(foreign).enabled)
                    throw new AssertionError("switch predictions did not converge");
                reconciled();
            } catch (Throwable error) {
                failure = error;
                done.countDown();
            }
        }

        void state(arc.net.Connection connection, StateSnapshotCallPacket packet) {
            if (done.getCount() == 0) return;
            packet.handled();
            if (Float.isNaN(first)) first = packet.waveTime;
            elapsed = first - packet.waveTime;
            rate = Byte.toUnsignedInt(packet.tps);
            // Join replays the existing graph at both ends. Act only after the two configs.
            if (requester && laserReplay == 3 && !linkedLaser) {
                var linkRequest = new mindustry.gen.TileConfigCallPacket();
                linkRequest.build = Vars.world.build(laser);
                linkRequest.value = new arc.math.geom.Point2[]{new arc.math.geom.Point2(48, 0)};
                connection.sendTCP(linkRequest);
                linkRequest.build.configured(null, linkRequest.value);
                laserChanged();
            }
            if (requester && edits == 2 && !sentTurn && elapsed - correctedAt > 90) {
                var turn = new mindustry.gen.RotateBlockCallPacket();
                turn.build = Vars.world.build(belt);
                turn.direction = true;
                // The generated server call forwards the turn to both peers.
                sentTurn = true;
                connection.sendUDP(turn);
            }
            if (rotated && elapsed - correctedAt > 360 && (!switchChecked || sources != 7 || disposal != 7 || flow != completeFlow) && elapsed - requestedAt >= 60) {
                requestedAt = elapsed;
                if (!switchChecked) {
                    var check = new mindustry.gen.RequestBlockSnapshotCallPacket();
                    check.pos = own;
                    connection.sendTCP(check);
                }
                for (int i = 0; i < 3; i++) {
                    if ((sources & 1 << i) != 0) continue;
                    var request = new mindustry.gen.RequestBlockSnapshotCallPacket();
                    request.pos = ((84 + 6 * i) << 16) | 109;
                    connection.sendTCP(request);
                }
                for (int i = 0; i < modules.length; i++) {
                    if ((flow & 1 << i) != 0) continue;
                    var request = new mindustry.gen.RequestBlockSnapshotCallPacket();
                    request.pos = modules[i];
                    connection.sendTCP(request);
                }
                for (int i = 0; i < inlets.length; i++) {
                    if ((disposal & 1 << i) != 0) continue;
                    var request = new mindustry.gen.RequestBlockSnapshotCallPacket();
                    request.pos = inlets[i];
                    connection.sendTCP(request);
                }
            }
            // No processor draws random numbers. Snapshots must preserve both
            // GlobalVars.rand words from the initial NetworkIO stream.
            if (packet.rand0 != mindustry.logic.GlobalVars.rand.seed0
                    || packet.rand1 != mindustry.logic.GlobalVars.rand.seed1
                    || (packet.rand0 == 0 && packet.rand1 == 0)) {
                failure = new AssertionError("logic random state changed");
                done.countDown();
            }
        }

        void blocks(mindustry.gen.BlockSnapshotCallPacket packet) {
            if (done.getCount() == 0) return;
            try {
                packet.handled();
                var in = new java.io.DataInputStream(new java.io.ByteArrayInputStream(packet.data));
                boolean pending = upper || lower;
                for (int i = 0; i < packet.amount; i++) {
                    int pos = in.readInt();
                    var block = Vars.content.block(in.readShort());
                    var build = block.newBuilding().create(block, mindustry.game.Team.sharded);
                    build.readSync(arc.util.io.Reads.get(in), build.version());
                    int x = pos >> 16;
                    if ((pos == laser || pos == oldEnd || pos == newEnd) && elapsed - correctedAt > 360) {
                        laserState(pos, build, true);
                        flow |= 1 << (pos == laser ? 19 : pos == oldEnd ? 20 : 21);
                        continue;
                    }
                    if (pos == receiverLane && elapsed - admittedAt > 360) {
                        if (block.id != 398 || build.enabled || waiting.type != mindustry.content.UnitTypes.mace
                                || !(build.getPayload() instanceof mindustry.world.blocks.payloads.UnitPayload cargo)
                                || cargo.unit.type != waiting.type || cargo.unit.team != waiting.team
                                || cargo.unit.health != waiting.health)
                            throw new AssertionError("passenger drift after payEnter");
                        flow |= 1 << 26;
                        continue;
                    }
                    if (rotated && (pos == belt || pos == peerBelt) && elapsed - correctedAt > 360) {
                        if (block.id != 257 || build.rotation != (pos == belt ? 1 : 0)
                                || Vars.world.build(pos).rotation != build.rotation)
                            throw new AssertionError("turn diverged at " + pos);
                        flow |= 1 << (pos == belt ? 24 : 25);
                        continue;
                    }
                    if ((pos == editNode || pos == editBattery) && elapsed - correctedAt > 360) {
                        if (edits != 2 || block.id != (pos == editNode ? 302 : 306)
                                || build.power.links.size != 0 || Vars.world.build(pos).power.links.size != 0)
                            throw new AssertionError("setblock links " + edits + " " + build.power.links);
                        flow |= 1 << (pos == editNode ? 22 : 23);
                        continue;
                    }
                    if (pos == accelerator && elapsed - correctedAt > 360) {
                        if (!(build instanceof mindustry.world.blocks.campaign.Accelerator.AcceleratorBuild pad)
                                || pad.progress()!=1f || pad.items.total()!=25000)
                            throw new AssertionError("accelerator " + build.progress() + " stock " + build.items.total());
                        capacity = pad.getMaximumAccepted(mindustry.content.Items.copper);
                        if (capacity!=21000) throw new AssertionError("accelerator capacity " + capacity);
                        flow |= 1 << 18;
                        continue;
                    }
                    if (pos == barrier && elapsed - correctedAt > 360) {
                        if (!(build instanceof mindustry.world.blocks.defense.ShieldWall.ShieldWallBuild wall)
                                || !(wall.shield>0 && wall.health>300))
                            throw new AssertionError("wall recovery " + build.health);
                        wallHealth = wall.health;
                        flow |= 65536;
                        continue;
                    }
                    if (pos == scanner && elapsed - correctedAt > 360) {
                        if (!(build instanceof mindustry.world.blocks.defense.Radar.RadarBuild radar)
                                || !(radar.progress>0 && radar.health>30))
                            throw new AssertionError("radar recovery " + build.health);
                        radarHealth = radar.health;
                        flow |= 131072;
                        continue;
                    }
                    if (pos == gun && elapsed - correctedAt > 360) {
                        if (block.id != 349 || build.timeScale()!=1.5f || !(build.health > 70 && build.health<=build.maxHealth))
                            throw new AssertionError("target speed " + build.timeScale() + " health " + build.health);
                        flow |= 32768;
                        continue;
                    }
                    if (pos == landing && elapsed - correctedAt > 360) {
                        if (!(build instanceof mindustry.world.blocks.campaign.LandingPad.LandingPadBuild b)
                                || b.arriving != null || b.config != mindustry.content.Items.copper
                                || b.items.get(b.config) != 100 || Math.abs(b.liquids.get(mindustry.content.Liquids.water)) > 0.001f)
                            throw new AssertionError("unsettled pad with " + build.items.total() + " items");
                        flow |= 16384;
                        continue;
                    }
                    if (pos == heater && elapsed - correctedAt > 360) {
                        if (!build.enabled || block.id != 418 || build.sense(mindustry.logic.LAccess.heat) != 1000)
                            throw new AssertionError("heat source reading " + build.sense(mindustry.logic.LAccess.heat));
                        flow |= 8192;
                        continue;
                    }
                    if (pos == half && elapsed - correctedAt > 360) {
                        if (!(build instanceof mindustry.world.blocks.logic.MessageBlock.MessageBuild b)
                                || b.message.length() != 1 || b.message.charAt(0) != 55357)
                            throw new AssertionError("incomplete pair was lost");
                        flow |= 4096;
                        continue;
                    }
                    if (pos == board && elapsed - correctedAt > 360) {
                        if (!(build instanceof mindustry.world.blocks.logic.MessageBlock.MessageBuild b)
                                || !"hp 7 / 8 \ud83d\ude00".contentEquals(b.message))
                            throw new AssertionError("processor message " + build.config());
                        flow |= 2048;
                        continue;
                    }
                    if (pos == bank && elapsed - correctedAt > 360) {
                        if (block != mindustry.content.Blocks.battery) throw new AssertionError("missing battery");
                        charge = build.power.status * block.consPower.capacity;
                        if (!(charge >= 110 && charge <= 130)) throw new AssertionError("one coal charged " + charge);
                        flow |= 1024;
                        continue;
                    }
                    if (pos == dryTank && elapsed - correctedAt > 360) {
                        filled = build.liquids.get(mindustry.content.Liquids.water);
                        if (block.id != 289 || build.enabled || Math.round(filled) != 120)
                            throw new AssertionError("conduit wake delivered " + filled);
                        flow |= 512;
                        continue;
                    }
                    if (pos == logicVault) {
                        if (block != mindustry.content.Blocks.vault) throw new AssertionError("missing logic vault");
                        copper = build.items.get(mindustry.content.Items.copper);
                        int reading = build.items.get(mindustry.content.Items.lead);
                        if (reading < lastReading || reading > copper || copper - reading > 1)
                            throw new AssertionError("processor read " + reading + " with " + copper + " delivered");
                        if (firstReading < 0) firstReading = reading;
                        lastReading = reading;
                        logicSamples++;
                        if (elapsed - correctedAt > 360 && reading > firstReading) {
                            if (build.items.get(mindustry.content.Items.carbide)!=2)
                                throw new AssertionError("accelerator efficiency or progress sensor");
                            panelWidth = build.items.get(mindustry.content.Items.sporePod);
                            if (panelWidth!=52)
                                throw new AssertionError("width of allied panels " + panelWidth);
                            rebuilt = build.items.get(mindustry.content.Items.blastCompound);
                            if (rebuilt!=3)
                                throw new AssertionError("tower plan, efficiency and wall " + rebuilt);
                            shipyard = build.items.get(mindustry.content.Items.tungsten);
                            if (shipyard!=28)
                                throw new AssertionError("assembly stock, fuel and progress " + shipyard);
                            poweredStations = build.items.get(mindustry.content.Items.phaseFabric);
                            if (poweredStations!=5)
                                throw new AssertionError("powered stations " + poweredStations);
                            salvage = build.items.get(mindustry.content.Items.coal);
                            shipped = build.items.get(mindustry.content.Items.scrap);
                            if (salvage!=1 || shipped!=300)
                                throw new AssertionError("typed sensor " + salvage + " shipped " + shipped);
                            production = build.items.get(mindustry.content.Items.surgeAlloy);
                            if (production!=4)
                                throw new AssertionError("unit production readings " + production);
                            stock = build.items.get(mindustry.content.Items.beryllium);
                            progress = build.items.get(mindustry.content.Items.oxide);
                            if (stock!=75 || progress!=100)
                                throw new AssertionError("second driver stock " + stock + " progress " + progress);
                            active = build.items.get(mindustry.content.Items.plastanium);
                            if (active!=4) throw new AssertionError("source, router, self and dry slag checks " + active);
                            operating = build.items.get(mindustry.content.Items.pyratite);
                            if (operating!=2) throw new AssertionError("wall + radar efficiency " + operating);
                            percent = build.items.get(mindustry.content.Items.metaglass);
                            repaired = build.items.get(mindustry.content.Items.sand);
                            if (percent!=150 || repaired<=70)
                                throw new AssertionError("projector reads " + percent + "% health " + repaired);
                            landed = build.items.get(mindustry.content.Items.titanium);
                            if (landed != 100) throw new AssertionError("logic reads " + landed + " delivered items");
                            temperature = build.items.get(mindustry.content.Items.thorium);
                            if (temperature != 333) throw new AssertionError("logic reads " + temperature + " heat");
                            energy = build.items.get(mindustry.content.Items.graphite);
                            mirrored = build.items.get(mindustry.content.Items.silicon);
                            if (mirrored != 120) throw new AssertionError("logic reads " + mirrored + " water");
                            logicVerified = true;
                        }
                        continue;
                    }
                    if ((pos == factory || pos == upgrade) && elapsed - correctedAt > 360) {
                        int expected = pos == factory ? 4 : 7;
                        if (block.id != (pos == factory ? 378 : 380) || command(build) != expected
                                || command(Vars.world.build(pos)) != expected)
                            throw new AssertionError("unit command reverted at " + pos);
                        if (pos == factory && (plans != 3 || !Integer.valueOf(-1).equals(build.config())
                                || !Integer.valueOf(-1).equals(Vars.world.build(factory).config())))
                            throw new AssertionError("deselected factory plan returned");
                        flow |= pos == factory ? 128 : 256;
                        continue;
                    }
                    if (pos == own && elapsed - correctedAt > 360) {
                        if (block.id != 431 || build.enabled || Vars.world.build(own).enabled ||
                                !Vars.world.build(foreign).enabled)
                            throw new AssertionError("switch state changed after convergence");
                        switchChecked = true;
                        continue;
                    }
                    if ((pos == direct || pos == linked) && elapsed - ruleAt > 360 && elapsed - correctedAt > 360) {
                        int expected = pos == direct ? 0 : 1;
                        if (block.id != 266 || build.enabled || build.items.total() != expected ||
                                build.items.get(mindustry.content.Items.copper) != expected)
                            throw new AssertionError("unloader receiver " + pos + " items=" + build.items);
                        flow |= pos == direct ? 32 : 64;
                        continue;
                    }
                    if ((pos & 65535) == 122 && elapsed - correctedAt > 360) {
                        if (pos == conduit) {
                            residual = build.liquids.get(mindustry.content.Liquids.slag);
                            if (block.id != 286 || !(residual >= 0 && residual <= 2f)
                                    || build.liquids.get(mindustry.content.Liquids.water) != 0f)
                                throw new AssertionError("blocked conduit residual=" + residual);
                            flow |= 1;
                        } else if (pos == sink) {
                            if (block.id != 289 || build.liquids.get(mindustry.content.Liquids.water) != 120f
                                    || build.liquids.get(mindustry.content.Liquids.slag) != 0f)
                                throw new AssertionError("downstream liquid changed");
                            flow |= 2;
                        } else if (pos == beam) {
                            int[] expected = {beam + 6, beam - (6 << 16), beam - 6};
                            if (block.id != 317 || !java.util.Arrays.equals(build.power.links.toArray(), expected))
                                throw new AssertionError("beam links=" + build.power.links);
                            flow |= 4;
                        } else if (pos == unloader || pos == outlet) {
                            boolean from = pos == unloader;
                            float water = build.liquids.get(mindustry.content.Liquids.water);
                            if (block.id != (from ? 409 : 289) || build.enabled != from
                                    || !(Math.abs(water - (from ? 40f : 48f)) <= 0.011f))
                                throw new AssertionError("payload fluid at " + pos + " water=" + water);
                            if (from && build.getPayload() instanceof mindustry.world.blocks.payloads.BuildPayload cargo
                                    && (cargo.build.block.id != 290 ||
                                        cargo.build.liquids.get(mindustry.content.Liquids.water) > 0.011f))
                                throw new AssertionError("payload not drained");
                            flow |= from ? 8 : 16;
                        }
                        for (int j = 0; j < inlets.length; j++) {
                            if (pos != inlets[j]) continue;
                            if (j == 2) {
                                if (block != mindustry.content.Blocks.slagIncinerator
                                        || build.liquids.get(mindustry.content.Liquids.slag) != 10f
                                        || build.efficiency != 1f)
                                    throw new AssertionError("slag supply at " + pos + " efficiency=" + build.efficiency);
                            } else {
                                float water = build.liquids.get(mindustry.content.Liquids.water);
                                if (block != mindustry.content.Blocks.liquidSource || water != (j == 0 ? 9990f : 10000f))
                                    throw new AssertionError("incinerator feed at " + pos + " water=" + water);
                            }
                            disposal |= 1 << j;
                        }
                        continue;
                    }
                    if ((pos & 65535) == 109 && (x == 84 || x == 90 || x == 96)) {
                        if (block != mindustry.content.Blocks.liquidSource)
                            throw new AssertionError("missing liquid source at " + pos);
                        float water = build.liquids.get(mindustry.content.Liquids.water);
                        float slag = build.liquids.get(mindustry.content.Liquids.slag);
                        if (build.enabled != (x != 96) || slag != 320f ||
                                water != (x == 84 ? 5000f : x == 90 ? 10000f : 0f))
                            throw new AssertionError("source x=" + x + " water=" + water
                                + " slag=" + slag + " enabled=" + build.enabled);
                        if (elapsed > 360) sources |= 1 << ((x - 84) / 6);
                        continue;
                    }
                    if (pos == ((80 << 16) | 100) || pos == ((100 << 16) | 100)) {
                        if (block != mindustry.content.Blocks.massDriver)
                            throw new AssertionError("missing mass driver at " + pos);
                        boolean sender = (pos >> 16) == 80;
                        int copper = build.items.get(mindustry.content.Items.copper);
                        int lead = build.items.get(mindustry.content.Items.lead);
                        if (copper != (sender ? 0 : 35) || lead != (sender ? 0 : 18)
                                || build.items.total() != copper + lead) {
                            // A newly joined client may see a packet before either
                            // barrel has turned, or while the load is in flight.
                            if (elapsed > 180 || sent > 0 && sender || delivered > 0 && !sender)
                                throw new AssertionError("driver " + pos + " stocks=" + copper + "/" + lead);
                        } else if (sender) sent++;
                        else delivered++;
                        continue;
                    }
                    if (pos != ((71 << 16) | 98) && pos != ((71 << 16) | 102)) continue;
                    int count = build.items.get(mindustry.content.Items.copper);
                    if (block != mindustry.content.Blocks.vault || count != build.items.total())
                        throw new AssertionError("unexpected vault content");
                    if ((pos & 65535) == 102) {
                        if (upper) throw new AssertionError("duplicate north vault");
                        north = count;
                        upper = true;
                    } else {
                        if (lower) throw new AssertionError("duplicate south vault");
                        south = count;
                        lower = true;
                    }
                }
                if (in.available() != 0) throw new AssertionError("trailing BlockSnapshot bytes");
                if (upper || lower) {
                    // NetServer flushes after the entry that takes a packet
                    // over 800 bytes. These two vaults can straddle that cut.
                    // Require the missing vault in the very next packet.
                    if (!upper || !lower) {
                        if (!pending && packet.data.length > 800) return;
                        throw new AssertionError("incomplete vault pair north=" + upper + " south=" + lower
                            + " pending=" + pending + " bytes=" + packet.data.length);
                    }
                    upper = lower = false;
                    if (pending) splitPairs++;
                    if (Math.abs(north - south) > 1)
                        throw new AssertionError("uneven distribution " + north + "/" + south);
                    // ConnectConfirm replays one snapshot. It can coincide
                    // with the global six-second broadcast on the same tick.
                    // Count that tick once, then require strictly more cargo.
                    if (elapsed == 0 && samples == 1 && north + south == prior) return;
                    if (north + south <= prior)
                        throw new AssertionError("stalled distribution " + north + "/" + south
                            + " previous=" + prior + " elapsed=" + elapsed);
                    prior = north + south;
                    samples++;
                    if (elapsed - correctedAt > 360) periodic = true;
                }
                if (samples >= 2 && periodic && prior > 360 && sent > 0 && delivered > 0
                        && sources == 7 && disposal == 7 && flow == completeFlow && switchChecked && logicVerified)
                    done.countDown();
            } catch (Throwable error) {
                failure = error;
                done.countDown();
            }
        }

        void verify() throws Exception {
            if (!done.await(22, TimeUnit.SECONDS) || failure != null || rate == 0)
                throw new AssertionError("router samples=" + samples + " elapsed=" + elapsed
                    + " copper=" + north + "/" + south + " sources=" + sources
                    + " logic=" + lastReading + "/" + copper + " disposal=" + disposal + " flow=" + flow + " payEnter=" + admittedAt + " corrections=" + corrections + " verified=" + switchChecked, failure);
            System.out.println("SMOKE_OK switches client=" + Version.buildString()
                + " received=" + (requester ? "undo" : "forward") + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK commands client=" + Version.buildString()
                + " received=" + (requester ? "undo" : "forward") + " orders=4/7 plans=" + plans + " selected=-1 ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK source client=" + Version.buildString()
                + " water=5000/10000/0 slag=320 ticks=" + elapsed);
            System.out.println("SMOKE_OK flow client=" + Version.buildString()
                + " rays=3 water=120 slag=" + residual + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK unloader client=" + Version.buildString()
                + " water=40/48 ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK access client=" + Version.buildString()
                + " direct=0 linked=1 ticks=" + (elapsed - ruleAt));
            System.out.println("SMOKE_OK disposal client=" + Version.buildString()
                + " hot=9990 cold=10000 slag=10 ticks=" + elapsed);
            System.out.println("SMOKE_OK mass driver client=" + Version.buildString() + " cargo=35/18"
                + " senderSnapshots=" + sent + " receiverSnapshots=" + delivered + " ticks=" + elapsed);
            if (energy != Math.round(charge)) throw new AssertionError("battery " + charge + " meter " + energy);
            System.out.println("SMOKE_OK payEnter client=" + Version.buildString()
                + " mace=1 ticks=" + (elapsed - admittedAt));
            System.out.println("SMOKE_OK turn client=" + Version.buildString()
                + " rotation=1 peer=0 ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK setblock client=" + Version.buildString()
                + " edits=" + edits + " links=0 ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK beam link client=" + Version.buildString()
                + " ends=3 ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK accelerator client=" + Version.buildString() + " capacity=" + capacity
                + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK screens client=" + Version.buildString() + " width=" + panelWidth
                + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK rebuild client=" + Version.buildString() + " checks=" + rebuilt
                + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK shipyard client=" + Version.buildString() + " checks=" + shipyard
                + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK station client=" + Version.buildString() + " powered=" + poweredStations
                + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK cargo client=" + Version.buildString() + " salvage=" + salvage
                + " shipped=" + shipped + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK production client=" + Version.buildString() + " readings=" + production
                + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK barrel client=" + Version.buildString() + " stock=" + stock
                + " progress=" + progress + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK active client=" + Version.buildString() + " checks=" + active
                + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK support client=" + Version.buildString() + " efficiency=" + operating
                + " radar=" + radarHealth + " wall=" + wallHealth + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK projector client=" + Version.buildString() + " speed=" + percent
                + " health=" + repaired + " ticks=" + (elapsed - correctedAt));
            if (arrivals != 1) throw new AssertionError("landing calls " + arrivals);
            System.out.println("SMOKE_OK landing client=" + Version.buildString() + " calls=" + arrivals
                + " copper=" + landed + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK heat client=" + Version.buildString() + " source=1000 plant=" + temperature
                + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK formatted client=" + Version.buildString() + " units=11 high=55357 ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK generator client=" + Version.buildString() + " coal=1 charge=" + charge
                + " meter=" + energy + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK conduit client=" + Version.buildString() + " mirrored=" + mirrored
                + " water=" + filled + " samples=" + logicSamples + " ticks=" + (elapsed - correctedAt));
            System.out.println("SMOKE_OK logic belt client=" + Version.buildString()
                + " lead=" + lastReading + " copper=" + copper + " samples=" + logicSamples + " ticks=" + elapsed);
            System.out.println("SMOKE_OK router client=" + Version.buildString()
                + " snapshots=" + samples + " tps=" + rate + " ticks=" + elapsed + " copper=" + north + "/" + south
                + " splitPairs=" + splitPairs);
        }
    }

    // Replay decoded mount input on a detached copy with the actual client
    // weapon. A new type-compatible round must appear without a CreateBullet RPC.
    private static boolean predicts(Unit source, int expected) {
        if (!source.isShooting || !source.spawnedByCore || source.dead || expected < 0) return false;
        Unit copy = source.type.create(source.team);
        copy.spawnedByCore = true;
        copy.set(source.x, source.y);
        copy.rotation = source.rotation;
        copy.isShooting = true;
        copy.aimX = source.aimX;
        copy.aimY = source.aimY;
        for (int i = 0; i < source.mounts.length; i++) {
            var input = source.mounts[i];
            var target = copy.mounts[i];
            target.shoot = input.shoot;
            target.rotate = input.rotate;
            target.aimX = input.aimX;
            target.aimY = input.aimY;
        }
        var shots = mindustry.gen.Groups.bullet;
        int before = shots.size();
        float delta = arc.util.Time.delta;
        copy.add();
        try {
            arc.util.Time.delta = 1f;
            for (int tick = 0; tick < 30 && before == shots.size(); tick++) {
                for (var mount : copy.mounts) mount.weapon.update(copy, mount);
            }
            for (int i = before; i < shots.size(); i++) {
                var b = shots.index(i);
                if (b.owner == copy && b.team == source.team && b.type.id == expected && b.damage > 0f)
                    return true;
            }
            return false;
        } finally {
            arc.util.Time.delta = delta;
            while (shots.size() > before) shots.index(shots.size() - 1).remove();
            copy.remove();
        }
    }

    /** Both peers must decode the same firing builder and chat message
     * before the older client is allowed to break the completed wall. */
    private static final class Mixed {
        final CountDownLatch building = new CountDownLatch(1), chat = new CountDownLatch(1);
        final CountDownLatch aimed = new CountDownLatch(1);
        final CountDownLatch ready = new CountDownLatch(1), builderReleased = new CountDownLatch(1);
        final CountDownLatch preview = new CountDownLatch(1);
        int previewGroup = -1, chunks;
        int firingUnit;
        String lastBuilder = "";
        int readings, together;
        final boolean sandbox;
        Mixed(boolean sandbox){this.sandbox=sandbox;}
        volatile Throwable failure;
        volatile String last = "no player snapshot";
        static final String text = "Ωxide 🌋";

        void accept(Entities entities) {
            if (builderReleased.getCount()==0) return;
            if (firingUnit != 0 && entities.units.containsKey(firingUnit)) {
                readings++;
                var actor = entities.units.get(firingUnit);
                lastBuilder = " ship=" + firingUnit + " active=" + actor.updateBuilding + " plans=" + actor.plans.size
                    + " players=" + entities.shipRefs + " controller=" + entities.controllers.get(firingUnit);
            }
            for (var player : entities.players.values()) {
                var unit = entities.ship(player);
                if (unit != null) observe(unit, player);
            }
        }

        void observe(Unit unit, Player player) {
            try {
                int id=unit.id;
                if(building.getCount()==0){
                    if (id==firingUnit) together++;
                    if(id==firingUnit && !player.shooting && !unit.updateBuilding && unit.plans.isEmpty()){
                        builderReleased.countDown();
                    }
                    return;
                }
                if(!player.shooting) return;
                last=player.name+" firing="+unit.isShooting+" active="+unit.updateBuilding
                    +" queue="+unit.plans.size+" aim="+unit.aimX+","+unit.aimY
                    +" chat="+player.typing+" rotation="+player.selectedRotation
                    +" selected="+player.selectedBlock+" cursor="+player.mouseX+","+player.mouseY
                    +" type="+unit.type+" heading="+unit.rotation+" mounts="+unit.mounts.length;
                if(!unit.plans.isEmpty())last+=" plan="+unit.plans.first();
                for(var m:unit.mounts)last+=" mount="+m.shoot+","+m.aimX+","+m.aimY;
                if(!player.typing || player.selectedBlock!=Vars.content.block(216) || player.selectedRotation!=3
                    || player.mouseX!=400f || player.mouseY!=800f || !unit.isShooting
                    || unit.aimX!=400f || unit.aimY!=800f || unit.plans.isEmpty()) return;
                var plan=unit.plans.first();
                if(plan.breaking || plan.block.id!=216 || plan.x!=45 || plan.y!=100) return;
                for(var mount:unit.mounts) if(mount.shoot && mount.aimX==400f && mount.aimY==800f){
                    if (!predicts(unit, mount.weapon.bullet.id)) continue;
                    if (!unit.updateBuilding) aimed.countDown();
                    if (unit.updateBuilding==sandbox) return;
                    firingUnit=id;
                    building.countDown();
                    return;
                }
            } catch(Throwable error){
                failure=error;
                aimed.countDown();
                building.countDown();
            }
        }

        ClientSnapshotCallPacket input(Client client, int id, boolean active) {
            var input=snapshot(client, id, 1);
            input.building=active;
            input.shooting=true;
            input.chatting=true;
            input.selectedRotation=3;
            return input;
        }

        // Two fragments from each version should reach only the peer,
        // as a 75-plan chunk and a 5-plan tail with a new server group ID.
        void sendPreview(Client client, boolean builder) {
            for (int start : new int[]{0, 40}) {
                var batch = new mindustry.gen.ClientPlanSnapshotCallPacket();
                batch.groupId = 9001;
                batch.plans = new mindustry.io.TypeIO.ClientBuildPlans();
                for (int i = start; i < start + 40; i++) {
                    batch.plans.add(new BuildPlan(i + 1, builder ? 41 : 42,
                        i % 4, Vars.content.block(257), i));
                }
                client.sendUDP(batch);
            }
        }

        void preview(mindustry.gen.ClientPlanSnapshotReceivedCallPacket packet, boolean builder) {
            try {
                packet.handled();
                if (packet.plans == null) return;
                int n = packet.plans.size;
                if (packet.groupId < 0 || packet.groupId == 9001 || (n != 75 && n != 5))
                    throw new AssertionError("unexpected preview batch " + packet.groupId + "/" + n);
                int index = n == 75 ? 0 : 75;
                for (var plan : packet.plans) {
                    if (plan.y != (builder ? 42 : 41) || plan.x != index + 1 || plan.block.id != 257
                            || plan.rotation != index % 4 || !Integer.valueOf(index).equals(plan.config))
                        throw new AssertionError("wrong preview or sender echo at " + index);
                    index++;
                }
                if (packet.groupId != previewGroup) {
                    previewGroup = packet.groupId;
                    chunks = 0;
                }
                chunks |= n == 75 ? 1 : 2;
                if (chunks == 3) preview.countDown();
            } catch (Throwable error) {
                failure = error;
                preview.countDown();
            }
        }

        void accept(SendMessageCallPacket2 packet){
            packet.handled();
            if("ready-to-build".equals(packet.unformatted))ready.countDown();
            if(text.equals(packet.unformatted) && packet.message.endsWith("[coral]]:[white] "+text)
                && packet.message.contains("oxide-")) chat.countDown();
        }

        void verify() throws Exception {
            // The first client becomes ready before the other JVM starts.
            // Start the snapshot deadline when its peer is connected.
            if(!chat.await(30,TimeUnit.SECONDS)) throw new AssertionError("missing builder chat");
            if(!building.await(10,TimeUnit.SECONDS) || failure!=null)
                throw new AssertionError("missing firing builder: "+last, failure);
        }
    }

    // The normal battle test builds off the line between the Dagger and
    // the core. A hostile shot must not interrupt a successful demolition.
    static int wallY = 100;

    static ClientSnapshotCallPacket snapshot(
            Connection connection, int snapshotId, int planMode) {
        ClientSnapshotCallPacket snapshot = new ClientSnapshotCallPacket();
        snapshot.snapshotID = snapshotId;
        snapshot.unitID = initialShip;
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
                new BuildPlan(buildX, wallY, 0, Vars.content.block(216), null));
        } else if (planMode == 2) {
            BuildPlan breaking = new BuildPlan();
            breaking.x = 45;
            breaking.y = wallY;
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

    static void awaitGate(String file) throws InterruptedException {
        var gate = java.nio.file.Path.of(file);
        long end = System.nanoTime() + TimeUnit.SECONDS.toNanos(15);
        while (!java.nio.file.Files.exists(gate)) {
            if (System.nanoTime() > end) throw new AssertionError("timeout waiting for " + gate);
            Thread.sleep(20);
        }
    }

    public static void main(String[] args) throws Exception {
        int port = args.length == 0 ? 6567 : Integer.parseInt(args[0]);
        Mining mining=args.length>1 && args[1].equals("mining")?new Mining():null;
        Refresh refresh=args.length>1 && args[1].equals("sync")?new Refresh():null;
        String role = args.length > 1 ? args[1] : "";
        Cargo cargo=role.equals("cargo")||role.equals("cargo-export")||role.equals("cargo-import")?new Cargo(args):null;
        CampaignTrace campaign=role.startsWith("campaign-")?new CampaignTrace(args[2].equals("restart")):null;
        FogTrace fog = role.startsWith("fog-") ? new FogTrace(Integer.parseInt(args[2])) : null;
        boolean returning = role.startsWith("return-");
        ResumeTrace resume=role.startsWith("resume-")?new ResumeTrace():null;
        if (role.isEmpty()) wallY = 104;
        var pending = new java.util.concurrent.ArrayBlockingQueue<Packets.ConnectPacket>(1);
        boolean cargoJoin = role.equals("cargo-join");
        boolean loading = role.equals("hold-stream");
        boolean replaced = loading || role.equals("hold-session");
        boolean takeover = role.equals("takeover");
        boolean custom = takeover && args.length > 3 && args[3].equals("custom");
        boolean duplicate = role.equals("duplicate");
        CountDownLatch loaded = new CountDownLatch(1);
        boolean joinOnly = role.equals("endpoint") || returning || role.equals("join-only") || cargoJoin || replaced || takeover;
        boolean consoleMode = args.length > 1 && args[1].equals("console");
        boolean builder = args.length > 1 && args[1].equals("mixed-builder");
        boolean breaker = args.length > 1 && args[1].equals("mixed-breaker");
        boolean mixed = builder || breaker;
        boolean sandbox=mixed && args[2].equals("sandbox");
        Mixed peers = mixed ? new Mixed(sandbox) : null;
        RouterTrace router = mixed && !sandbox ? new RouterTrace(builder) : null;
        SmokeContest contest = role.startsWith("contest-") ? new SmokeContest(args) : null;
        OrderProbe orders = role.startsWith("orders-") ? new SmokeOrders(args)
            : role.startsWith("lift-") ? new SmokeLift(args)
            : role.startsWith("assist-") ? new SmokeAssist(args) : null;
        SmokePilot pilot = role.startsWith("pilot-") ? new SmokePilot(args) : null;
        boolean delayed = args.length>1 && args[1].equals("handoff");
        int connectPort = contest != null ? Integer.parseInt(args[4])
            : delayed ? Integer.parseInt(args[2]) : port;
        Possession possession = delayed || (args.length>1 && args[1].equals("possession"))
            ? new Possession(delayed) : null;
        OperatorTrace operator = args.length > 1 && args[1].startsWith("operator-") ? new OperatorTrace() : null;
        boolean foreign = role.startsWith("foreign-");
        boolean blocked = duplicate || foreign || role.startsWith("banned-") || role.startsWith("recent-");
        Packets.KickReason expectedKick = replaced || duplicate ? Packets.KickReason.idInUse
            : foreign ? Packets.KickReason.whitelist
            : role.startsWith("recent-") ? Packets.KickReason.recentKick
            : blocked ? Packets.KickReason.banned : Packets.KickReason.kick;
        boolean oldClient = role.endsWith("-previous");
        CountDownLatch rejected = new CountDownLatch(1);
        CountDownLatch disconnected = new CountDownLatch(1);
        AtomicBoolean correctReason = new AtomicBoolean();
        AtomicBoolean whitelistNotice = new AtomicBoolean();
        RuleTrace trace = args.length > 2 && role.startsWith("rules-")
            ? new RuleTrace(args) : null;
        Version.init();
        if(campaign!=null)arc.Core.files=new arc.mock.MockFiles();
        String name = fog != null || campaign!=null || resume != null || mixed || contest != null || orders != null || pilot != null || trace != null || operator != null || blocked || returning ? "oxide-" + Version.buildString() : "smoke-join";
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
        if(campaign!=null || resume!=null || pilot!=null && pilot.rounds)Vars.logic=new mindustry.core.Logic();
        if(fog!=null||cargo!=null||campaign!=null||pilot!=null){
            Vars.fogControl=new mindustry.game.FogControl();
        }
        arc.Core.audio = new arc.mock.MockAudio();
        arc.Core.camera = new arc.graphics.Camera();
        Vars.controlPath = new mindustry.ai.ControlPathfinder();
        Vars.pathfinder = new mindustry.ai.Pathfinder();

        Host listing = discover(port, trace);
        if (operator != null || returning) {
            String description = returning ? "" : "prueba de red";
            if (!listing.name.equals("Óxido Ω") || !listing.description.equals(description)) {
                throw new AssertionError("stale discovery " + listing.name + " / " + listing.description);
            }
            System.out.println("SMOKE_OK listing client=" + Version.buildString()
                + " description=" + listing.description);
        }
        Client client = new Client(16384, ArcNetProvider.clientReadBufferSize,
            fog != null ? fog : trace != null ? trace : new ArcNetProvider.PacketSerializer());
        CountDownLatch joinedTraffic = new CountDownLatch(3);
        CountDownLatch statusReplies = new CountDownLatch(2);
        AtomicInteger tcpAck = new AtomicInteger(-1);
        AtomicInteger udpAck = new AtomicInteger(-1);
        AtomicInteger diagnostics = new AtomicInteger();
        AtomicInteger streams = new AtomicInteger();
        CountDownLatch interactionResponses = new CountDownLatch(2);
        CountDownLatch constructionResponses = new CountDownLatch(2);
        CountDownLatch deconstructionResponses = new CountDownLatch(2);
        AtomicBoolean beginPlaceSeen = new AtomicBoolean();
        AtomicBoolean constructFinishSeen = new AtomicBoolean();
        AtomicBoolean beginBreakSeen = new AtomicBoolean();
        AtomicBoolean deconstructFinishSeen = new AtomicBoolean();
        CountDownLatch combatResponses = new CountDownLatch(2);
        AtomicBoolean sawCoreBullet = new AtomicBoolean();
        AtomicInteger duplicateShots = new AtomicInteger();
        CountDownLatch mined = new CountDownLatch(1);
        AtomicInteger coreBullet = new AtomicInteger(-1);
        AtomicBoolean sawEnemyDeath = new AtomicBoolean();
        AtomicBoolean sawPlayerDeath = new AtomicBoolean();
        CountDownLatch playerDied = new CountDownLatch(1);
        CountDownLatch playerRespawned = new CountDownLatch(1);
        CountDownLatch replacementUnprivileged = new CountDownLatch(1);
        CountDownLatch replacementGranted = new CountDownLatch(1);
        CountDownLatch consolePackets = new CountDownLatch(4);
        AtomicBoolean confirmed = new AtomicBoolean();
        AtomicBoolean breakingStarted = new AtomicBoolean();
        AtomicBoolean miningStarted = new AtomicBoolean();
        AtomicBoolean deadBuildSent = new AtomicBoolean();
        AtomicBoolean deadBuildAccepted = new AtomicBoolean();
        AtomicInteger replacementUnit = new AtomicInteger(-1);
        CountDownLatch respawnMovement = new CountDownLatch(1);
        AtomicInteger playerSpawns = new AtomicInteger();
        AtomicInteger streamId = new AtomicInteger(-1);
        AtomicInteger streamTotal = new AtomicInteger(-1);
        ByteArrayOutputStream world = new ByteArrayOutputStream();

        client.addListener(new NetListener() {
            @Override
            public void connected(Connection connection) {
                Packets.ConnectPacket packet = new Packets.ConnectPacket();
                packet.versionType = custom ? "custom" : Version.type;
                packet.mods = new Seq<>();
                // The streamed Player must contain the display name after trimming
                // whitespace and discarding transparent markup.
                packet.name = operator == null ? name : " \t[clear]" + name + "  ";
                if (role.startsWith("banned-repeat-")) {
                    packet.name = name + ":" + name.toUpperCase(java.util.Locale.ROOT);
                }
                packet.locale = "en";
                packet.uuid = breaker || oldClient ? "CAcGBQQDAgE=" : "AQIDBAUGBwg=";
                // Two independent clients must also have independent per-server IDs.
                packet.usid = (foreign ? "other-" : "smoke-") + Version.buildString();
                packet.mobile = false;
                packet.color = 0xffa665ff;
                if (returning) pending.add(packet);
                else connection.sendTCP(packet);
            }

            // A player and its unit can straddle NetServer's 800-byte
            // boundary. Keep duplicate checks across every fragment of
            // one update. A final oversized fragment ends at the next
            // state snapshot. Never carry observations into a new world.
            private Entities pendingEntities;

            private void firstAvatar(Entities entities) {
                if (initialShip == -1 && confirmed.get()) {
                    var body = entities.ship(entities.players.get(Vars.player.id));
                    if (body != null && body.spawnedByCore) {
                        initialShip = body.id;
                        avatarReady.countDown();
                    }
                }
            }

            private void noteTraffic() {
                // Keep decoding broadcasts that overtake StreamBegin. Only
                // post-load packets can release the pilot with its real ID.
                if (pilot == null || confirmed.get()) joinedTraffic.countDown();
            }

            private void observe(Entities entities) {
                if (router != null && Float.isNaN(router.admittedAt) && entities.units.containsKey(RouterTrace.passenger))
                    router.waiting = entities.units.get(RouterTrace.passenger);
                firstAvatar(entities);
                if (orders!=null) orders.entity(entities);
                if (pilot!=null) pilot.entity(entities);
                if (peers!=null) peers.accept(entities);
            }

            @Override
            public synchronized void received(Connection connection, Object object) {
                if (pendingEntities!=null && object instanceof StateSnapshotCallPacket) {
                    observe(pendingEntities);
                    pendingEntities=null;
                }
                if (mixed && object instanceof mindustry.gen.DebugStatusClientCallPacket status) {
                    status.handled();
                    diagnostics.incrementAndGet();
                    if (status.value == 14 && tcpAck.compareAndSet(-1, status.lastClientSnapshot))
                        statusReplies.countDown();
                    return;
                }
                if (mixed && object instanceof mindustry.gen.DebugStatusClientUnreliableCallPacket status) {
                    status.handled();
                    diagnostics.incrementAndGet();
                    if (status.value == 14 && udpAck.compareAndSet(-1, status.lastClientSnapshot))
                        statusReplies.countDown();
                    return;
                }
                if (foreign && object instanceof mindustry.gen.InfoMessageCallPacket info) {
                    info.handled();
                    if (!"You are not whitelisted here.".equals(info.message)
                            || rejected.getCount() == 0 || !whitelistNotice.compareAndSet(false, true))
                        throw new AssertionError("expected one whitelist notice before kick");
                    return;
                }
                if (resume != null && object instanceof KickCallPacket kick) {
                    kick.handled();
                    if (resume.stage == 8 &&
                        "[accent]World loaded by console; reconnecting is required.".equals(kick.reason)) {
                        resume.kicked.countDown();
                    }
                    // Deliberately keep the client open until the server closes it.
                    return;
                }
                if (object instanceof mindustry.gen.KickCallPacket2 kick) {
                    kick.handled();
                    correctReason.set(kick.reason == expectedKick);
                    if (consoleMode && correctReason.get()) consolePackets.countDown();
                    rejected.countDown();
                    return;
                }
                if(campaign!=null && object instanceof mindustry.gen.WorldDataBeginCallPacket){
                    campaign.resets++;
                    Vars.logic.reset();
                    confirmed.set(false);
                }else if(pilot!=null && pilot.rounds && object instanceof mindustry.gen.WorldDataBeginCallPacket){
                    pendingEntities=null;
                    pilot.reset();
                    Vars.logic.reset();
                    confirmed.set(false);
                } else if((cargo!=null || resume!=null) && object instanceof mindustry.gen.WorldDataBeginCallPacket){
                    if(resume!=null){
                        // NetClient.worldDataBegin recreates TeamData via Logic.reset.
                        Vars.logic.reset();
                    }else{
                        mindustry.gen.Groups.clear();
                    }
                    confirmed.set(false);
                } else if(refresh!=null && object instanceof mindustry.gen.WorldDataBeginCallPacket){
                    refresh.begin();
                    confirmed.set(false);
                } else if (object instanceof Packets.StreamBegin begin) {
                    if(refresh!=null && !refresh.transfers.add(begin.id))
                        throw new AssertionError("duplicate world transfer ID "+begin.id);
                    streams.incrementAndGet();
                    streamId.set(begin.id);
                    streamTotal.set(begin.total);
                    pendingEntities=null;
                    world.reset();
                } else if (object instanceof Packets.StreamChunk chunk
                        && chunk.id == streamId.get()) {
                    world.writeBytes(chunk.data);
                    if (world.size() == streamTotal.get()
                            && confirmed.compareAndSet(false, true)) {
                        loadWorld(world.toByteArray(), name);
                        if (takeover && Vars.player.admin)
                            throw new AssertionError("wrong device inherited the old grant in the world stream");
                        if (loading) {
                            // A high-priority snapshot can overtake confirmation.
                            // Ping over the same TCP stream fences the attempted plan.
                            var early = snapshot(connection, 41, 1);
                            early.shooting = true;
                            early.unitID = -1;
                            connection.sendTCP(early);
                            var fence = new PingCallPacket();
                            fence.time = 444_555_666L;
                            connection.sendTCP(fence);
                            return;
                        }
                        if (returning) {
                            if (!Vars.player.admin) throw new AssertionError("missing admin after reconnect");
                            checkPlayers(port,Integer.parseInt(args[4]),"loaded");
                        }
                        if(refresh!=null)refresh.loaded();
                        // Inspect the map as loaded, before any post-confirm RPCs.
                        if(cargo!=null)cargo.replay();
                        if(cargoJoin)Cargo.checkMap(Integer.parseInt(args[2]),Integer.parseInt(args[3]));
                        if (mixed) {
                            // Only high-priority calls are dispatched while the world loads.
                            connection.sendTCP(new mindustry.gen.RequestDebugStatusCallPacket());
                            var request = new mindustry.gen.RequestAssetsCallPacket();
                            request.ids = new short[0];
                            connection.sendTCP(request);
                            connection.sendTCP(new mindustry.gen.RequestWorldCallPacket());
                        }
                        if(pilot!=null && pilot.rounds)pilot.beforeRoundConfirm(port);
                        connection.sendTCP(new ConnectConfirmCallPacket());
                        if (mixed) {
                            var choose = new mindustry.gen.MenuBuilderChooseCallPacket();
                            choose.menuId = 7;
                            choose.results = new mindustry.ui.builder.MenuResult("sí");
                            choose.results.token = 91;
                            choose.results.values.put("test", true);
                            choose.results.values.put("slider", 7.5f);
                            choose.results.values.put("name", "🪐");
                            connection.sendTCP(choose);
                        }
                        if (router != null) router.predict(connection);
                        if(cargo!=null)return;
                        if (fog != null) { fog.initial(); return; }
                        if(campaign!=null){campaign.loaded();return;}
                        if(resume!=null){
                            resume.loaded(connection);
                            return;
                        }
                        if ((possession != null || contest != null || orders != null || pilot != null || operator != null) && mindustry.gen.Groups.player.getByID(Vars.player.id) == null) {
                            mindustry.gen.Groups.player.add(Vars.player);
                        }
                        if (pilot != null) pilot.worldLoaded();
                        if (trace != null) {
                            trace.check(Vars.state.rules);
                            return;
                        }
                        if (operator != null || joinOnly || consoleMode || mixed || contest != null || orders != null || pilot != null
                                || possession != null || refresh != null || mining != null) {
                            return;
                        }
                        var core = (mindustry.world.blocks.storage.CoreBlock)Vars.world.tile(40, 100).block();
                        coreBullet.set(core.unitType.weapons.first().bullet.id);
                        System.out.println("SMOKE_OK spawn core=" + core.name + " ship=" + core.unitType.name
                            + " bullet=" + coreBullet.get());
                        Thread buildUpdates = new Thread(() -> {
                            try {
                                avatar();
                                connection.sendUDP(snapshot(connection, 1, 1));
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

                    }
                } else if (campaign!=null && (object instanceof mindustry.gen.ResearchedCallPacket
                         || object instanceof mindustry.gen.SectorCaptureCallPacket)) {
                    campaign.message(object);
                } else if (campaign!=null && object instanceof mindustry.gen.SetRulesCallPacket rpc) {
                    campaign.edit(rpc);
                } else if (router != null && object instanceof mindustry.gen.SetRulesCallPacket rpc) {
                    router.rules(rpc);
                } else if (trace != null && object instanceof mindustry.gen.SetRulesCallPacket rpc) {
                    rpc.handled();
                    trace.check(rpc.rules);
                } else if (fog != null && object instanceof mindustry.gen.HiddenSnapshotCallPacket hidden) {
                    fog.observe(hidden);
                } else if (orders != null && orders.packet(object)) {
                    return;
                } else if (pilot != null && pilot.lifecycle(object)) {
                    return;
                } else if (object instanceof PlayerSpawnCallPacket spawn) {
                    if (pilot != null) pilot.spawn(spawn);
                    noteTraffic();
                    if (playerSpawns.incrementAndGet() == 2 && sawPlayerDeath.get()) {
                        playerRespawned.countDown();
                    }
                } else if (object instanceof EntitySnapshotCallPacket packet) {
                    noteTraffic();
                    if (trace != null || campaign!=null || fog!=null) return;
                    var entities = pendingEntities==null ? new Entities() : pendingEntities;
                    pendingEntities=null;
                    entities.append(packet);
                    if(pilot!=null || orders!=null || peers!=null){
                        if(packet.data.length>800)pendingEntities=entities;
                        else observe(entities);
                        return;
                    }
                    firstAvatar(entities);
                    if (takeover && confirmed.get()) {
                        var self = entities.players.get(Vars.player.id);
                        if (self != null && entities.ship(self) != null) {
                            if (!self.admin) replacementUnprivileged.countDown();
                            else if (replacementUnprivileged.getCount() == 0) replacementGranted.countDown();
                        }
                        return;
                    }
                    if (operator != null && confirmed.get()) {
                        operator.roles(connection, entities);
                        return;
                    }
                    if(cargo!=null){cargo.entity(entities);return;}
                    if(mining!=null){
                        mining.entity(entities);
                        return;
                    }
                    if(refresh!=null){
                        refresh.entity(entities);
                        return;
                    }
                    if (contest != null) {
                        contest.accept(entities);
                        return;
                    }
                    if (possession != null) {
                        possession.accept(connection, entities);
                        return;
                    }
                    var live = entities.ship(entities.players.get(Vars.player.id));
                    if (live == null) return;
                    int id = live.id;
                    if (id == initialShip && !sawCoreBullet.get() && predicts(live, coreBullet.get())) {
                        sawCoreBullet.set(true);
                        combatResponses.countDown();
                    }
                    if (!sawPlayerDeath.get() || id == initialShip || !live.spawnedByCore) return;
                    if (replacementUnit.compareAndSet(-1, id)) {
                        ClientSnapshotCallPacket moved = snapshot(connection, 500, 0);
                        moved.unitID = id;
                        moved.x = 328f;
                        moved.viewX = 328f;
                        connection.sendUDP(moved);
                    } else if (replacementUnit.get() == id && respawnMovement.getCount() > 0
                            && live.x == 328f && live.y == 800f) {
                        respawnMovement.countDown();
                    }
                } else if (router != null && object instanceof mindustry.gen.LandingPadLandedCallPacket packet) {
                    packet.handled();
                    if (packet.tile != null && packet.tile.pos() == RouterTrace.landing) router.arrivals++;
                } else if (router != null && object instanceof mindustry.gen.UnitBuildingControlSelectCallPacket packet) {
                    router.admit(packet);
                } else if (router != null && object instanceof mindustry.gen.RotateBlockCallPacket packet) {
                    router.rotate(packet);
                } else if (router != null && object instanceof mindustry.gen.SetTileCallPacket packet) {
                    router.edit(packet);
                } else if (router != null && object instanceof mindustry.gen.TileConfigCallPacket packet) {
                    router.correction(packet);
                } else if (router != null && object instanceof mindustry.gen.BlockSnapshotCallPacket packet) {
                    if (confirmed.get() && !Float.isNaN(router.first)) router.blocks(packet);
                } else if (cargo!=null && object instanceof mindustry.gen.BlockSnapshotCallPacket packet) {
                    try{cargo.snapshotBlocks(packet);}
                    catch(Throwable e){cargo.failed=e;cargo.continuous.countDown();}
                } else if (mining!=null && object instanceof mindustry.gen.SetPositionCallPacket moved) {
                    mining.correction(moved);
                } else if (mining!=null && confirmed.get() && object instanceof mindustry.gen.BlockSnapshotCallPacket blocks) {
                    mining.block(blocks);
                } else if (object instanceof StateSnapshotCallPacket state) {
                    if(mining!=null && confirmed.get())mining.state(state);
                    if(cargo!=null)cargo.state(state);
                    if(campaign!=null && confirmed.get())campaign.state(state);
                    if (router != null && confirmed.get()) router.state(connection, state);
                    if (operator != null && confirmed.get()) operator.check(state);
                    noteTraffic();
                } else if (operator != null && object instanceof mindustry.gen.TraceInfoCallPacket traceInfo) {
                    operator.trace(traceInfo, oldClient ? "CAcGBQQDAgE=" : "AQIDBAUGBwg=");
                } else if (object instanceof PingResponseCallPacket reply) {
                    reply.handled();
                    if (resume != null) {
                        resume.confirmed(reply.time);
                        return;
                    }
                    if (loading && reply.time == 444_555_666L) loaded.countDown();
                    interactionResponses.countDown();
                } else if(mining!=null && object instanceof mindustry.gen.TransferItemToCallPacket item){
                    mining.transfer(item);
                } else if(peers!=null && object instanceof mindustry.gen.ClientPlanSnapshotReceivedCallPacket plans){
                    peers.preview(plans, builder);
                } else if(peers!=null && object instanceof SendMessageCallPacket2 chat){
                    peers.accept(chat);
                } else if(refresh!=null && object instanceof SendMessageCallPacket2 notice){
                    notice.handled();
                    if (notice.playersender == null && notice.unformatted == null
                            && notice.message.contains("only /sync every 5 seconds")) refresh.cooldown.countDown();
                    if(notice.playersender==null && notice.unformatted==null
                            && "Piloto Ω\nListo 🌋".equals(notice.message))refresh.welcomes++;
                } else if (object instanceof SendMessageCallPacket system) {
                    system.handled();
                    if(refresh!=null && ("[accent]"+name+"[accent] has connected.").equals(system.message))
                        refresh.notices++;
                    if(consoleMode && system.message.startsWith("[accent][Server][] "))
                        consolePackets.countDown();
                } else if (object instanceof SendMessageCallPacket2 reply) {
                    reply.handled();
                    if("smoke-chat-158".equals(reply.unformatted))interactionResponses.countDown();
                } else if (object instanceof UpdateGameOverCallPacket) {
                    consolePackets.countDown();
                } else if (object instanceof KickCallPacket) {
                    consolePackets.countDown();
                } else if (object instanceof BeginPlaceCallPacket packet) {
                    packet.handled();
                    if (packet.x == 46 && packet.y == wallY) deadBuildAccepted.set(true);
                    if (packet.x != 45 || packet.y != wallY || packet.result.id != 216) return;
                    if (beginPlaceSeen.compareAndSet(false, true)) constructionResponses.countDown();
                } else if(cargo!=null && object instanceof mindustry.gen.PickedBuildPayloadCallPacket packet){
                    packet.handled();
                    if(packet.onGround && packet.unit!=null && packet.unit.id==cargo.id && packet.build==cargo.from.build){
                        if(cargo.prebuilt)packet.handleClient();
                        cargo.picked.countDown();
                    }
                } else if(cargo!=null && object instanceof mindustry.gen.PayloadDroppedCallPacket packet){
                    packet.handled();
                    if(packet.unit!=null && packet.unit.id==cargo.id && packet.x==cargo.to.worldx() && packet.y==cargo.to.worldy()){
                        if(cargo.prebuilt)packet.handleClient();
                        cargo.dropped.countDown();
                    }
                } else if (object instanceof ConstructFinishCallPacket packet) {
                    packet.handled();
                    if (pilot != null) {pilot.rebuilt(packet);return;}
                    if(cargo!=null){
                        if(!cargo.refresh && packet.tile==cargo.from && packet.block==mindustry.content.Blocks.berylliumWall){
                            packet.handleClient();
                            cargo.built.countDown();
                        }else if(cargo.prepare && packet.tile==cargo.reference && packet.block==mindustry.content.Blocks.breach){
                            packet.handleClient();
                            cargo.tower.countDown();
                        }
                        return;
                    }
                    if (packet.tile != null && packet.tile.x == 46 && packet.tile.y == wallY) deadBuildAccepted.set(true);
                    if (packet.tile == null || packet.tile.x != 45 || packet.tile.y != wallY || packet.block.id != 216) return;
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
                    if (packet.x != 45 || packet.y != wallY) return;
                    if (beginBreakSeen.compareAndSet(false, true)) deconstructionResponses.countDown();
                } else if (object instanceof DeconstructFinishCallPacket packet) {
                    packet.handled();
                    if (pilot != null) {pilot.removed(packet);return;}
                    if (packet.tile == null || packet.tile.x != 45 || packet.tile.y != wallY || packet.block.id != 216) return;
                    if (deconstructFinishSeen.compareAndSet(false, true)) deconstructionResponses.countDown();
                    if (mixed) return;
                    if (miningStarted.compareAndSet(false, true)) {
                        Thread miningUpdates = new Thread(() -> {
                            try {
                                connection.sendUDP(snapshot(connection, 200, 3));
                                if (!mined.await(4, TimeUnit.SECONDS)) return;
                                for (int id = 300; id <= 308; id++) {
                                    connection.sendUDP(snapshot(connection, id, 4));
                                    Thread.sleep(100);
                                }
                                // Leave the core's footprint so a surviving anti-air
                                // attacker has a clear shot at the flying player.
                                for (int id = 309; id <= 324 && !sawPlayerDeath.get(); id++) {
                                    var exposed = snapshot(connection, id, 0);
                                    exposed.x = exposed.viewX = 324f + (id - 308) * 5f;
                                    connection.sendUDP(exposed);
                                    Thread.sleep(100);
                                }
                            } catch (InterruptedException interrupted) {
                                Thread.currentThread().interrupt();
                            }
                        }, "smoke-join-mining-updates");
                        miningUpdates.setDaemon(true);
                        miningUpdates.start();
                    }
                } else if (miningStarted.get() && object instanceof mindustry.gen.TransferItemToCallPacket item) {
                    item.handled();
                    if (item.unit != null && item.unit.id == initialShip && item.item == mindustry.content.Items.copper
                            && item.amount == 1 && Math.abs(item.x - 280f) <= 4f && Math.abs(item.y - 800f) <= 4f
                            && item.build != null && item.build.pos() == ((40 << 16) | 100)) mined.countDown();
                } else if (object instanceof CreateBulletCallPacket bullet) {
                    bullet.handled();
                    if (Boolean.getBoolean("smoke.events"))
                        System.out.println("bullet " + bullet.type.id + " team " + bullet.team.id + " at " + bullet.x + "," + bullet.y);
                    if (bullet.type != mindustry.content.Bullets.fireball) duplicateShots.incrementAndGet();
                } else if (object instanceof UnitDeathCallPacket death) {
                    death.handled();
                    if (Boolean.getBoolean("smoke.events"))
                        System.out.println("death " + death.uid + " player " + initialShip);
                    if (death.uid == 3_000_000 && sawEnemyDeath.compareAndSet(false, true)) {
                        combatResponses.countDown();
                    } else if (death.uid == initialShip && sawPlayerDeath.compareAndSet(false, true)) {
                        playerDied.countDown();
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
                disconnected.countDown();
                if (!blocked && !loading && resume == null && joinedTraffic.getCount() != 0) {
                    System.err.println(
                        "disconnected before post-join traffic: " + reason
                            + " protocolError=" + connection.getLastProtocolError());
                }
            }
        });

        client.start();
        try {
            client.connect(5000, HOST, connectPort, connectPort);
            if (returning) {
                var packet = pending.poll(5, TimeUnit.SECONDS);
                if (packet == null) throw new AssertionError("missing ArcNet connection");
                System.out.println("REGISTERED " + Version.buildString());
                awaitGate(args[2]);
                checkPlayers(port,Integer.parseInt(args[4]),"registered");
                client.sendTCP(packet);
            }
            if (blocked) {
                if (!rejected.await(10, TimeUnit.SECONDS) || !disconnected.await(5, TimeUnit.SECONDS)
                        || streamTotal.get() >= 0 || !correctReason.get()
                        || (foreign && !whitelistNotice.get())) {
                    throw new AssertionError("expected " + expectedKick + " before the world stream and disconnect");
                }
                System.out.println("SMOKE_OK rejected client=" + Version.buildString() + " reason=" + expectedKick.name());
                return;
            }
            if (replaced) {
                if (!(loading ? loaded : joinedTraffic).await(12, TimeUnit.SECONDS))
                    throw new AssertionError("old client did not reach " + role);
                checkPlayers(port, loading ? 0 : 1, role);
                System.out.println("HOLDING " + role + " id=" + Vars.player.id);
                if (!rejected.await(40, TimeUnit.SECONDS) || !correctReason.get()
                        || !disconnected.await(5, TimeUnit.SECONDS))
                    throw new AssertionError("old connection remained live or got wrong kick reason");
                System.out.println("SMOKE_OK displaced client=" + Version.buildString() + " reason=idInUse");
                return;
            }
            if (!joinedTraffic.await(10, TimeUnit.SECONDS)) {
                throw new AssertionError(
                    "timed out: world=" + world.size() + "/" + streamTotal.get()
                        + " confirmed=" + confirmed.get()
                        + " missingPostJoinPackets=" + joinedTraffic.getCount()
                        + " protocolError=" + client.getLastProtocolError());
            }
            if (fog != null) {
                fog.check(client);
                return;
            }
            if(role.equals("endpoint")){
                if(!listing.name.equals(args[2]) || !client.isConnected() || !confirmed.get())
                    throw new AssertionError("unexpected startup listing "+listing.name);
                checkPlayers(port,1,"endpoint");
                System.out.println("SMOKE_OK endpoint client="+Version.buildString()+" host="+HOST+" port="+port);
                return;
            }
            if(campaign!=null){
                if(!campaign.done.await(45,TimeUnit.SECONDS) || !client.isConnected() ||
                   campaign.resets!=campaign.stage-1 || (!campaign.restart&&(!campaign.capture||!campaign.advanced))){
                    throw new AssertionError("missing campaign world or capture at "+campaign.stage);
                }
                System.out.println("SMOKE_OK campaign client="+Version.buildString()+" restart="+campaign.restart
                    +" worlds="+campaign.stage+" notifications="+campaign.received.size());
                return;
            }
            if (operator != null) {
                if (!operator.done.await(60, TimeUnit.SECONDS) || operator.failure != null
                        || operator.roleStage != 3 || !operator.traced || !client.isConnected()) {
                    throw new AssertionError("operator stage=" + operator.stage, operator.failure);
                }
                System.out.println("SMOKE_OK operator client=" + Version.buildString()
                    + " paused=true wave=4 items=22 capacity=" + operator.capacity);
                if (!rejected.await(15, TimeUnit.SECONDS) || !disconnected.await(5, TimeUnit.SECONDS)
                        || !correctReason.get()) {
                    throw new AssertionError("expected kick and TCP close after fillitems");
                }
                System.out.println("SMOKE_OK expelled client=" + Version.buildString() + " reason=kick");
                return;
            }
            if(resume!=null){
                if(!resume.nativeDone.await(70,TimeUnit.SECONDS) || resume.failure!=null || !client.isConnected())
                    throw new AssertionError("resume stage="+resume.stage,resume.failure);
                System.out.println("SMOKE_OK resume client="+Version.buildString()+" loads="+resume.stage+" reconnects=0");
                if(!resume.kicked.await(25,TimeUnit.SECONDS))throw new AssertionError("JSON reconnect reason");
                if(!disconnected.await(4,TimeUnit.SECONDS))throw new AssertionError("server kept the old JSON session open");
                Vars.logic.reset();
                confirmed.set(false);
                client.reconnect(5000);
                if(!resume.done.await(15,TimeUnit.SECONDS) || resume.failure!=null || !client.isConnected())
                    throw new AssertionError("JSON stage="+resume.stage,resume.failure);
                System.out.println("SMOKE_OK json client="+Version.buildString()+" serverClosed=true reconnects=1");
                return;
            }
            if(cargo!=null){
                cargo.check(client);
                if(!cargo.prebuilt)java.nio.file.Files.writeString(java.nio.file.Path.of(args[2]),cargo.from.pos()+" "+cargo.to.pos()
                    +(cargo.prepare?" "+cargo.reference.pos():"")+"\n");
                return;
            }
            if(mining!=null){
                mining.check(client);
                return;
            }
            if(refresh!=null){
                Thread.sleep(550);
                avatar();
                refresh.check(client,playerSpawns);
                return;
            }
            if (trace != null) {
                if (trace.failure != null) throw new AssertionError("initial rules", trace.failure);
                System.out.println("RULES_READY " + Version.buildString());
                if (!trace.updates.await(60, TimeUnit.SECONDS) || trace.failure != null || !client.isConnected()) {
                    throw new AssertionError("rules stage=" + trace.next, trace.failure);
                }
                System.out.println("SMOKE_OK rules client=" + Version.buildString() + " states=" + trace.next
                    + " maxWire=" + trace.maxWire + " maxPayload=" + trace.maxPayload);
                return;
            }
            if (orders != null) {
                orders.run(client);
                return;
            }
            if (pilot != null) {
                pilot.run(client);
                return;
            }
            if (contest != null) {
                contest.run(client);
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
                if (delayed) possession.handoff(client);
                return;
            }
            if (mixed) {
                avatar();
                Thread.sleep(550);
                if (Vars.state.rules.infiniteResources!=sandbox) throw new AssertionError("unexpected game mode");
                peers.sendPreview(client, builder);
                System.out.println("MIXED_READY " + Version.buildString());
                int expected = 1;
                if (builder) {
                    var chat=new SendChatMessageCallPacket();
                    chat.message=Mixed.text;
                    client.sendTCP(chat);
                    // Keep submitting real snapshots while the body turns.
                    // A fixed number of inputs can expire between two server
                    // frames and leave the heading outside Gamma's firing cone.
                    int id=0;
                    long deadline=System.nanoTime()+TimeUnit.SECONDS.toNanos(15);
                    while(peers.aimed.getCount()!=0 || peers.ready.getCount()!=0
                            || peers.preview.getCount()!=0) {
                        if(peers.failure!=null || System.nanoTime()>=deadline)
                            throw new AssertionError("builder not ready: aim="+peers.aimed.getCount()
                                +" peer="+peers.ready.getCount()+" preview="+peers.previewGroup+" "+peers.last,peers.failure);
                        client.sendUDP(peers.input(client,++id,false));
                        Thread.sleep(80);
                    }
                    client.sendUDP(peers.input(client,++id,true));
                    expected=id+1;
                } else {
                    if(!peers.chat.await(30,TimeUnit.SECONDS) || !peers.aimed.await(15,TimeUnit.SECONDS)
                            || peers.failure!=null)
                        throw new AssertionError("missing aim before construction: "+peers.last,peers.failure);
                    // The server publishes previews every half second. Both
                    // peers must stay in the roster until both deliveries.
                    if(!peers.preview.await(10,TimeUnit.SECONDS) || peers.failure!=null)
                        throw new AssertionError("missing builder preview "+peers.previewGroup,peers.failure);
                    var ready=new SendChatMessageCallPacket();
                    ready.message="ready-to-build";
                    client.sendTCP(ready);
                }
                if (!constructionResponses.await(30, TimeUnit.SECONDS)) {
                    throw new AssertionError("missing place events, begin=" + beginPlaceSeen
                        + " finish=" + constructFinishSeen);
                }
                peers.verify();
                // Release the build button and clear the plan before the second
                // player starts a conflicting order on this tile. Both clients
                // must see this transition, whichever unit updates first.
                if (builder) client.sendUDP(snapshot(client, expected, 0));
                if (!peers.builderReleased.await(10, TimeUnit.SECONDS) || peers.failure!=null) {
                    throw new AssertionError("missing idle builder after placement" + peers.lastBuilder
                            + " readings=" + peers.readings + " together=" + peers.together,
                            router!=null && router.failure!=null ? router.failure : peers.failure);
                }
                if (breaker) client.sendUDP(snapshot(client, 1, 2));
                if (!deconstructionResponses.await(10, TimeUnit.SECONDS) || !client.isConnected()) {
                    throw new AssertionError("missing break events, begin=" + beginBreakSeen
                        + " finish=" + deconstructFinishSeen);
                }
                if (router != null) router.verify();
                if (!peers.preview.await(10, TimeUnit.SECONDS) || peers.failure != null)
                    throw new AssertionError("missing team preview group " + peers.previewGroup, peers.failure);
                System.out.println("SMOKE_OK preview client=" + Version.buildString() + " records=80 batches=75/5");
                client.sendTCP(new mindustry.gen.RequestDebugStatusCallPacket());
                if (!statusReplies.await(4, TimeUnit.SECONDS) || tcpAck.get() != expected || udpAck.get() != expected)
                    throw new AssertionError("status replies TCP=" + tcpAck + " UDP=" + udpAck + " expected=" + expected);
                if (diagnostics.get() != 2 || streams.get() != 1)
                    throw new AssertionError("unsolicited diagnostics or streams " + diagnostics + " / " + streams);
                System.out.println("SMOKE_OK diagnostic client=" + Version.buildString() + " flags=14 ack=" + expected);
                if (duplicateShots.get() != 0) throw new AssertionError("duplicate rounds " + duplicateShots);
                System.out.println("SMOKE_OK mixed client=" + Version.buildString()
                    + " role=" + args[1] + " place=true idle=true break=true mode=" + args[2] + " firingBuilder=true chat=true predictedShot=true duplicateCalls=0");
                return;
            }
            if (joinOnly) {
                if (takeover) {
                    if (!replacementUnprivileged.await(10, TimeUnit.SECONDS))
                        throw new AssertionError("wrong device inherited the old grant in sync");
                    System.out.println("REPLACEMENT id=" + Vars.player.id + " admin=false");
                    awaitGate(args[2]);
                    if (!replacementGranted.await(10, TimeUnit.SECONDS))
                        throw new AssertionError("new grant did not reach the replacement");
                    System.out.println("REPLACEMENT_GRANTED id=" + Vars.player.id);
                    checkPlayers(port, 1, "replaced");
                    if (playerSpawns.get() != 1) throw new AssertionError("unexpected avatar count");
                }
                if(cargoJoin)System.out.println("SMOKE_OK cargo reconnect from="+args[2]+" to="+args[3]);
                if (returning) {
                    System.out.println("REJOINED " + Version.buildString() + " admin=true");
                    awaitGate(args[3]);
                    client.sendTCP(new ConnectConfirmCallPacket());
                    checkPlayers(port,2,"confirmed");
                }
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
            // NetClient discards chat received in a connection's first 500 ms.
            Thread.sleep(550);
            SendChatMessageCallPacket chat = new SendChatMessageCallPacket();
            chat.message = "smoke-chat-158";
            client.sendTCP(chat);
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
            if (duplicateShots.get() != 0) throw new AssertionError("duplicate rounds " + duplicateShots);
            if (!mined.await(5, TimeUnit.SECONDS)) throw new AssertionError("no copper delivery");
            if (!combatResponses.await(5, TimeUnit.SECONDS)) {
                throw new AssertionError(
                    "missing combat responses=" + combatResponses.getCount()
                        + " coreBullet=" + sawCoreBullet + " enemyDeath=" + sawEnemyDeath
                        + " protocolError=" + client.getLastProtocolError());
            }
            // The Zenith travels across the map before it can kill the
            // pilot. Only start the respawn deadline once that death is
            // observed. A premature second spawn cannot satisfy the wait.
            if (!playerDied.await(15, TimeUnit.SECONDS)) {
                throw new AssertionError("missing player death for " + initialShip
                    + " spawns=" + playerSpawns + " protocolError=" + client.getLastProtocolError());
            }
            if (!playerRespawned.await(4, TimeUnit.SECONDS) || playerSpawns.get() != 2) {
                throw new AssertionError("expected one replacement after player death, spawns="
                    + playerSpawns + " protocolError=" + client.getLastProtocolError());
            }
            if (!respawnMovement.await(4, TimeUnit.SECONDS)) {
                throw new AssertionError("missing movement for replacement unit=" + replacementUnit);
            }
            Thread.sleep(1200);
            if (!deadBuildSent.get() || deadBuildAccepted.get()) {
                throw new AssertionError("dead build sent=" + deadBuildSent + " accepted=" + deadBuildAccepted);
            }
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
                    + " mining=true predictedShot=true duplicateCalls=0 unitDeath=true"
                    + " playerDeath=true respawn=true respawnMovement=true deadBuildBlocked=true");
        } finally {
            client.stop();
        }
    }
}
