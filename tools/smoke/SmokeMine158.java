import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

import arc.net.Client;
import arc.net.Connection;
import arc.net.DcReason;
import arc.net.NetListener;
import arc.struct.Seq;
import arc.util.io.Reads;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.core.Version;
import mindustry.core.World;
import mindustry.game.Team;
import mindustry.gen.BlockSnapshotCallPacket;
import mindustry.gen.ConnectConfirmCallPacket;
import mindustry.gen.CreateBulletCallPacket;
import mindustry.gen.Groups;
import mindustry.gen.PlayerSpawnCallPacket;
import mindustry.gen.RequestBlockSnapshotCallPacket;
import mindustry.net.ArcNetProvider;
import mindustry.net.Host;
import mindustry.net.Net;
import mindustry.net.NetConnection;
import mindustry.net.Packets;
import mindustry.world.blocks.defense.ShockMine.ShockMineBuild;

/** Verifies ShockMine base sync, damage on the wire and server-side lightning. */
public final class SmokeMine158 {
    private static final int MINE = (58 << 16) | 100;

    private static Net clientNet() {
        return new Net(new Net.NetProvider() {
            public void connectClient(String ip, int port, Runnable success) {}
            public void sendClient(Object object, boolean reliable) {}
            public void disconnectClient() {}
            public void discoverServers(arc.func.Cons<Host> found, Runnable done) { done.run(); }
            public void pingHost(String address, int port, arc.func.Cons<Host> valid,
                                 arc.func.Cons<Exception> failed) {}
            public void hostServer(int port) {}
            public Iterable<? extends NetConnection> getConnections() {
                return java.util.List.of();
            }
            public void closeServer() {}
        });
    }

    public static void main(String[] args) throws Exception {
        int port = args.length == 0 ? 6591 : Integer.parseInt(args[0]);
        // Server rejects mismatched builds (NetClient/KickReason); the
        // scenario runs against any server generation by overriding
        // -Doxide.smoke.build (159.7 evaluation).
        Version.build = Integer.getInteger("oxide.smoke.build", 158);
        Vars.headless = true;
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new GameState();
        Vars.world = new World();
        Vars.net = clientNet();
        Groups.init();
        Vars.world.resize(128, 128).fill();
        Vars.world.tile(58, 100).setBlock(Blocks.shockMine, Team.sharded, 0);

        Client client = new Client(16384, 16384, new ArcNetProvider.PacketSerializer());
        ByteArrayOutputStream world = new ByteArrayOutputStream();
        AtomicInteger streamId = new AtomicInteger(-1);
        AtomicInteger streamTotal = new AtomicInteger(-1);
        AtomicBoolean requested = new AtomicBoolean();
        AtomicBoolean snapshotVerified = new AtomicBoolean();
        AtomicInteger duplicateShots = new AtomicInteger();
        CountDownLatch damaged = new CountDownLatch(1);
        CountDownLatch snapshotLatch = new CountDownLatch(1);

        client.addListener(new NetListener() {
            @Override
            public void connected(Connection connection) {
                Packets.ConnectPacket packet = new Packets.ConnectPacket();
                packet.versionType = "official";
                packet.mods = new Seq<>();
                packet.name = "mine-158";
                packet.locale = "en";
                packet.uuid = "bWluZS0xNTg=";
                packet.usid = "";
                packet.color = 0xffa665ff;
                connection.sendTCP(packet);
            }

            @Override
            public synchronized void received(Connection connection, Object object) {
                try {
                    if (object instanceof Packets.StreamBegin begin) {
                        streamId.set(begin.id);
                        streamTotal.set(begin.total);
                        world.reset();
                    } else if (object instanceof Packets.StreamChunk chunk
                            && chunk.id == streamId.get()) {
                        world.writeBytes(chunk.data);
                        if (world.size() == streamTotal.get()) {
                            connection.sendTCP(new ConnectConfirmCallPacket());
                        }
                    } else if (object instanceof PlayerSpawnCallPacket
                            && requested.compareAndSet(false, true)) {
                        RequestBlockSnapshotCallPacket request =
                            new RequestBlockSnapshotCallPacket();
                        request.pos = MINE;
                        connection.sendTCP(request);
                    } else if (object instanceof BlockSnapshotCallPacket packet) {
                        packet.handled();
                        if (packet.amount == 1 && verifyMine(packet)
                                && snapshotVerified.compareAndSet(false, true)) {
                            snapshotLatch.countDown();
                        }
                    } else if (object instanceof mindustry.gen.BuildHealthUpdateCallPacket health) {
                        health.handled();
                        for (int i = 0; i < health.buildings.size; i += 2) {
                            if (health.buildings.get(i) == MINE
                                    && Float.intBitsToFloat(health.buildings.get(i + 1)) <= 43f)
                                damaged.countDown();
                        }
                    } else if (object instanceof CreateBulletCallPacket) {
                        duplicateShots.incrementAndGet();
                    }
                } catch (Throwable error) {
                    error.printStackTrace();
                    snapshotLatch.countDown();
                }
            }

            @Override
            public void disconnected(Connection connection, DcReason reason) {
                if (!snapshotVerified.get()) {
                    System.err.println("disconnected before mine verification: " + reason);
                    snapshotLatch.countDown();
                }
            }
        });

        client.start();
        try {
            client.connect(5000, "127.0.0.1", port, port);
            if (!snapshotLatch.await(5, TimeUnit.SECONDS) || !snapshotVerified.get()) {
                throw new AssertionError("ShockMine snapshot was not verified");
            }
            if (!damaged.await(15, TimeUnit.SECONDS) || !client.isConnected() || duplicateShots.get() != 0) {
                throw new AssertionError(
                    "mine combat failed: connected=" + client.isConnected()
                        + " damaged=" + damaged.getCount() + " duplicate=" + duplicateShots.get());
            }
            Thread.sleep(1100); // wait through a legacy JSON checkpoint
            System.out.println(
                "ok shockMine=true officialReadSync=true"
                    + " damaged=true duplicateCalls=0");
        } finally {
            client.stop();
        }
    }

    private static boolean verifyMine(BlockSnapshotCallPacket packet) throws Exception {
        ByteArrayInputStream bytes = new ByteArrayInputStream(packet.data);
        DataInputStream input = new DataInputStream(bytes);
        int position = input.readInt();
        int block = input.readShort();
        if (position != MINE || block != Blocks.shockMine.id) return false;
        ShockMineBuild build = (ShockMineBuild)Vars.world.tile(58, 100).build;
        build.readSync(Reads.get(input), build.version());
        if (build.health <= 0f || build.health > 50f || bytes.available() != 0) {
            throw new AssertionError(
                "ShockMineBuild mismatch: health=" + build.health
                    + " remaining=" + bytes.available());
        }
        return true;
    }
}
