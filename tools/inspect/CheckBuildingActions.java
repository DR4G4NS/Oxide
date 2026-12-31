import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import java.util.zip.InflaterInputStream;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.io.TypeIO;
import mindustry.net.*;

/** Send a C2S payload to the generated handler and compare the resulting
 * live object, the action filter's input and both recipients' data. */
public final class CheckBuildingActions {
    static final int at = (20 << 16) | 18;
    static final int source = (5 << 16) | 7;
    static int block, flags, id, mask, forwards, undos, filters;
    static boolean filtered;
    static byte[] reply;

    static AssertionError mismatch(String what) {
        return new AssertionError("block=" + block + " flags=" + flags + " " + what);
    }

    static byte[] blob(DataInputStream in) throws IOException {
        byte[] data = new byte[in.readUnsignedShort()];
        in.readFully(data);
        return data;
    }

    static byte[] expanded(byte[] b, int start) throws IOException {
        var in = new DataInputStream(new ByteArrayInputStream(b, start, b.length - start));
        if (in.readUnsignedByte() != 14) throw mismatch("missing program");
        var bytes = in.readNBytes(in.readInt());
        if (in.read() != -1) throw mismatch("trailing program");
        return new InflaterInputStream(new ByteArrayInputStream(bytes)).readAllBytes();
    }

    static void compare(String field, byte[] rust, byte[] jar, int offset) throws IOException {
        if (Arrays.equals(rust, jar)) return;
        if ((block >= 432 && block <= 434 || block == 443) &&
            Arrays.equals(rust, 0, offset, jar, 0, offset) &&
            Arrays.equals(expanded(rust, offset), expanded(jar, offset))) return;
        throw mismatch(field + " Rust=" + HexFormat.of().formatHex(rust) + " JAR=" + HexFormat.of().formatHex(jar));
    }

    static final class Peer extends NetConnection {
        final int bit;
        Peer(int bit) {
            super("127.0.0." + bit);
            this.bit = bit;
            hasConnected = true;
        }
        public void close() {}
        public void send(Object obj, boolean reliable) {
            if (obj instanceof TileConfigCallPacket || obj instanceof RotateBlockCallPacket) {
                if (reliable != (id == 147) || (mask & bit) != 0 || Net.getPacketId((Packet)obj) != (byte)id)
                    throw mismatch("transport or duplicate delivery");
                var buf = new ByteArrayOutputStream();
                ((Packet)obj).write(new Writes(new DataOutputStream(buf)));
                if (mask != 0 && !Arrays.equals(reply, buf.toByteArray())) throw mismatch("divergent recipients");
                reply = buf.toByteArray();
                mask |= bit;
            }
        }
    }

    static void run(DataInputStream in, Peer peer, int index) throws Exception {
        Groups.clear();
        CheckShipping.init();
        Vars.state.rules.sector = null;
        block = in.readUnsignedShort();
        flags = in.readUnsignedByte();
        peer.uuid = (flags & 128) == 0 ? "case-" + index : "rate-player";
        int target = in.readInt();
        id = in.readUnsignedByte();
        var owner = Team.get(new int[]{0, 1, 2, 255}[flags & 3]);
        Vars.state.rules.editor = (flags & 4) != 0;
        var player = peer.player = Player.create();
        player.id = 1;
        player.name = "pilot";
        player.con = peer;
        player.team(Team.sharded);
        if ((flags & 8) == 0) player.unit(UnitTypes.alpha.create(Team.sharded));
        var other = CheckPads.place(source, 265);
        other.configured(null, Items.graphite);
        var tile = Vars.world.tile(at);
        tile.setBlock(Vars.content.block(block), owner, 0);
        var build = tile.build;
        build.updateProximity();
        if (Vars.world.build(target) != build) throw mismatch("target is not a linked tile");
        var payload = new ByteArrayOutputStream();
        var out = new DataOutputStream(payload);
        out.writeInt(target);
        byte[] obj = blob(in);
        boolean command = obj[0]==23 || obj[0]==5 && obj[1]==16;
        if (command) build.configured(null,Vars.content.unitCommand(7));
        boolean plan = block == 377 && (obj[0] == 1 || (obj[0] == 5 && obj[1] == 6));
        if (plan) {
            var factory = (mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild)build;
            if (obj[0] == 1) factory.configured(null, -1);
            if (Arrays.equals(obj, new byte[]{5, 6, 0, 0})) factory.configured(null, UnitTypes.dagger);
            factory.configured(null, Vars.content.unitCommand(0));
            factory.progress = 12.5f;
        }
        if (Arrays.equals(obj, new byte[]{12, -1, -1, -1, -1})) build.configured(null, Items.lead);
        out.write(obj);
        Packet p = Net.newPacket((byte)id);
        var input = new DataInputStream(new ByteArrayInputStream(payload.toByteArray()));
        p.read(new Reads(input), payload.size());
        mask = 0;
        filtered = false;
        reply = null;
        Vars.net.handleServerReceived(peer, p);
        if (input.read() != -1) throw mismatch("unread input");
        if (in.readBoolean() != filtered) throw mismatch("action filter JAR=" + filtered + " actor=" + player.team() + " owner=" + build.team + " mask=" + mask + " requests=" + (undos + forwards));
        int expected = in.readUnsignedByte();
        if (mask != expected) throw mismatch("mask Rust=" + expected + " JAR=" + mask);
        if (mask != 0) {
            if (mask == 1) undos++;
            else forwards++;
            compare("reply", blob(in), reply, 8);
        }
        if (in.readUnsignedByte() != build.rotation) throw mismatch("rotation");
        var buffer = new ByteArrayOutputStream();
        TypeIO.writeObject(new Writes(new DataOutputStream(buffer)), build.config());
        compare("current config", blob(in), buffer.toByteArray(), 0);
        if (plan) {
            var factory = (mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild)build;
            int expectedId = in.readUnsignedByte();
            float progress = in.readFloat();
            int actual = factory.command == null ? 255 : factory.command.id;
            if (expectedId != actual || progress != factory.progress)
                throw mismatch("factory order/progress Rust=" + expectedId + "/" + progress
                    + " JAR=" + actual + "/" + factory.progress);
        }
        if (command) {
            var actual = build instanceof mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild f ?
                f.command : ((mindustry.world.blocks.units.Reconstructor.ReconstructorBuild)build).command;
            int expectedId = in.readUnsignedByte();
            if (actual==null || actual.id!=expectedId)
                throw mismatch("factory command Rust="+expectedId+" JAR="+actual);
        }
    }

    public static void main(String[] args) throws Exception {
        var dir = Path.of(args[0]);
        CheckRoundState.init(dir);
        var peer = new Peer(1);
        Vars.net = CheckForwarding.server(List.of(peer, new Peer(2)));
        Vars.netServer.admins.addActionFilter(action -> {
            if (filtered || action.tile.pos() != at || action.type != (id == 103 ?
                    Administration.ActionType.rotate : Administration.ActionType.configure))
                throw mismatch("wrong action or origin");
            filtered = true;
            filters++;
            return (flags & 16) != 0;
        });
        int cases = 0;
        try (var input = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("building-actions.bin"))))) {
            while (input.available() > 0) {
                run(input, peer, cases);
                cases++;
            }
        }
        System.out.println("OK building actions build=" + Version.buildString() + " cases=" + cases
                           + " filters=" + filters + " undos=" + undos + " forwarded=" + forwards);
    }
}
