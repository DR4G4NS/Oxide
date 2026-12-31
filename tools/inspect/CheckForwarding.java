import arc.math.geom.Vec2;
import java.io.*;
import java.lang.reflect.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.*;

/** Invoke each generated forwarder with a three-client server transport. */
public final class CheckForwarding {
    static final int POS = (6 << 16) | 8;
    static final Map<Integer, Delivery> actual = new TreeMap<>();
    static int recipients;

    static final class Delivery {
        final byte[] data;
        final boolean reliable;
        int mask;
        Delivery(byte[] data, boolean reliable) { this.data = data; this.reliable = reliable; }
    }

    static final class Peer extends NetConnection {
        final int bit;
        Peer(int bit) {
            super("127.0.0." + bit);
            this.bit = bit;
            hasConnected = true;
        }
        public void close() {}
        public void send(Object packet, boolean reliable) {
            var buffer = ByteBuffer.allocate(2048);
            CheckRoundState.codec.write(buffer, packet);
            var body = Arrays.copyOf(buffer.array(), buffer.position());
            var delivery = actual.computeIfAbsent(body[0] & 255, k -> new Delivery(body, reliable));
            if (delivery.reliable != reliable || !Arrays.equals(delivery.data, body) || (delivery.mask & bit) != 0)
                throw new AssertionError("duplicate or divergent delivery for " + packet.getClass());
            delivery.mask |= bit;
            recipients++;
        }
    }

    static Net server(List<? extends NetConnection> peers) {
        var provider = (Net.NetProvider)Proxy.newProxyInstance(CheckForwarding.class.getClassLoader(),
            new Class<?>[]{Net.NetProvider.class}, (instance, method, params) -> {
                if (method.isDefault()) return InvocationHandler.invokeDefault(instance, method, params);
                if (method.getName().equals("getConnections")) return peers;
                throw new AssertionError("unexpected provider operation " + method.getName());
            });
        return new Net(provider) {
            public boolean server() { return true; }
            public boolean client() { return false; }
            public boolean active() { return true; }
            public void send(Object value, boolean reliable) { provider.sendAllServer(value, reliable); }
        };
    }

    static void collect(int playerId) throws Exception {
        var sender = new Peer(1);
        Vars.net = server(List.of(sender, new Peer(2), new Peer(4)));
        var actor = sender.player = Player.create();
        actor.id = playerId;
        actor.con = sender;
        var building = CheckPads.place(POS, 266);
        var unit = UnitTypes.dagger.create(Team.sharded);
        unit.id = 402;
        int[] ids = {45, 402};
        var destination = new Vec2(-7.25f, 66.75f);
        for (Method method : Call.class.getDeclaredMethods()) {
            if (!method.getName().endsWith("__forward")) continue;
            method.setAccessible(true);
            Object[] extra = switch (method.getName().replace("__forward", "")) {
                case "commandBuilding" -> new Object[]{ids, destination};
                case "commandUnits" -> new Object[]{ids, building, unit, destination, true, false};
                case "deletePlans" -> new Object[]{ids};
                case "pingLocation" -> new Object[]{destination.x, destination.y, "café"};
                case "requestItem" -> new Object[]{building, Items.lead, 17};
                case "rotateBlock" -> new Object[]{building, true};
                case "setPlayerTeamEditor" -> new Object[]{Team.get(255)};
                case "setUnitCommand" -> new Object[]{ids, UnitCommand.moveCommand};
                case "setUnitStance" -> new Object[]{ids, UnitStance.stop, true};
                case "tileConfig" -> new Object[]{building, Items.lead};
                case "transferInventory" -> new Object[]{building};
                case "unitClear" -> new Object[]{};
                case "unitControl" -> new Object[]{unit};
                default -> throw new AssertionError("new forwarder " + method);
            };
            var params = new ArrayList<Object>(List.of(sender, actor));
            Collections.addAll(params, extra);
            method.invoke(null, params.toArray());
        }
    }

    public static void main(String[] args) throws Exception {
        var root = Path.of(args[0]);
        CheckRoundState.init(root);
        CheckShipping.init();
        Net recipient = new Net(null) {
            public boolean active() { return true; }
            public boolean client() { return true; }
            public boolean server() { return false; }
        };
        try (var input = new DataInputStream(Files.newInputStream(root.resolve("forwarding.bin")))) {
            collect(input.readInt());
            if (actual.size() != 13) throw new AssertionError("forward count " + actual.size());
            while (input.available() > 0) {
                int mask = input.readUnsignedByte();
                boolean reliable = input.readBoolean();
                int length = input.readUnsignedShort();
                byte[] rust = input.readNBytes(length);
                int kind = rust[0] & 255;
                var delivery = actual.remove(kind);
                if (delivery == null || (mask != delivery.mask) || (reliable != delivery.reliable)
                    || rust.length != length || !Arrays.equals(rust, delivery.data))
                    throw new AssertionError("id=" + kind + " mask=" + mask + " JAR=" +
                        (delivery == null ? "missing" : delivery.mask + " first differing byte=" +
                         Arrays.mismatch(rust, delivery.data) + " expected=" + HexFormat.of().formatHex(delivery.data)));
                var frame = ByteBuffer.wrap(rust);
                var host = Vars.net;
                try {
                    Vars.net = recipient;
                    var packet = (Packet)CheckRoundState.codec.read(frame);
                    packet.handled();
                    if (frame.hasRemaining()) throw new AssertionError("unread bytes for " + kind);
                } finally {
                    Vars.net = host;
                }
            }
        }
        if (!actual.isEmpty()) throw new AssertionError("missing forwards " + actual.keySet());
        System.out.println("OK forwarding build=" + Version.buildString() + " classes=13 recipients=" + recipients);
    }
}
