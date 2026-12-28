import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.ai.types.LogicAI;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.net.*;
import mindustry.world.Tile;
import mindustry.world.blocks.ControlBlock;

/** Resolve the actual unit reference in the generated server handler.
 * The action filter and the two connections observe independent results. */
public final class CheckPossession {
    static final int site = (20 << 16) | 21;
    static int mode, filters, calls, rows, forwarded, retired, waiting, deferred;
    static String context;
    static void check(String field, int rust, int jar) {
        if (rust != jar) throw new AssertionError(context+" "+field+" Rust="+rust+" JAR="+jar);
    }

    static void compare(DataInputStream in, boolean delayed) throws IOException {
        var frames = new ByteArrayOutputStream();
        var actual = CheckForwarding.actual;
        for (int id : new int[]{160,158}) {
            var delivery = actual.remove(id);
            if (delivery == null) continue;
            if (!delivery.reliable || delivery.mask != (id == 160 ? 3 : 2))
                throw new AssertionError(context+" wrong audience for "+id);
            frames.writeBytes(delivery.data);
            if (id == 158) forwarded++;
            else if (delayed) deferred++;
            else retired++;
        }
        if (!actual.isEmpty()) throw new AssertionError(context+" extra replies "+actual.keySet());
        byte[] rust = in.readNBytes(in.readUnsignedShort()), jar = frames.toByteArray();
        if (!Arrays.equals(rust,jar))
            throw new AssertionError(context+" control frames Rust="+HexFormat.of().formatHex(rust)+" JAR="+HexFormat.of().formatHex(jar));
    }

    static void run(DataInputStream in, CheckForwarding.Peer peer) throws Exception {
        Groups.clear();
        Time.clear();
        Vars.state = new GameState();
        Vars.indexer = new BlockIndexer();
        int kind = in.readShort();
        mode = in.readUnsignedByte();
        int avatar = in.readInt(), source = in.readInt(), tag = in.readUnsignedByte(), id = in.readInt();
        context = "kind="+kind+" mode="+mode+" reference="+tag+"/"+id;
        Vars.state.rules.unitCap = 100;
        Vars.state.rules.possessionAllowed = mode != 3;
        Vars.state.rules.env = 1;
        for (int y=0; y<40; y++) for (int x=0; x<40; x++) Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var team = Team.sharded;
        var target = mode == 2 ? Team.crux : team;
        peer.uuid = "control-" + rows;
        var p = peer.player = Player.create();
        p.con = peer;
        p.team(team);
        p.name = "pilot";
        p.id = 1;
        CheckRespawn.core(team,8,8,341);
        Unit old = UnitTypes.alpha.create(team);
        old.id = avatar;
        old.spawnedByCore = true;
        old.set(80f,80f);
        if (source != 0) {
            var previous = UnitTypes.flare.create(team);
            previous.id = source;
            previous.dockedType = UnitTypes.alpha;
            previous.set(80f,80f);
            previous.add();
            p.unit(previous);
        } else if (mode != 1) {
            old.add();
            p.unit(old);
        }
        Unit requested = null;
        if (kind >= 252 || kind == -4) {
            var tile = Vars.world.tile(site);
            tile.setBlock(Vars.content.block(kind == -4 ? 270 : kind),target);
            if (kind != -4) requested = ((ControlBlock)tile.build).unit();
        } else if (kind >= 0) {
            requested = Vars.content.unit(kind).create(target);
            requested.id = id;
            requested.set(160f,168f);
            requested.add();
            if (mode == 6) requested.dead = true;
            if (mode == 7 || mode == 8) {
                var ctrl = new LogicAI();
                var processor = mode == 7 ? Blocks.microProcessor : Blocks.worldProcessor;
                ctrl.controller = processor.newBuilding().create(processor,team);
                requested.controller(ctrl);
            }
        }
        if (mode == 5 && requested != null) {
            var other = Player.create();
            other.team(team);
            other.unit(requested);
        }
        var buf = new ByteArrayOutputStream();
        var out = new DataOutputStream(buf);
        out.writeByte(tag);
        out.writeInt(id);
        var packet = new UnitControlCallPacket();
        packet.read(new Reads(new DataInputStream(new ByteArrayInputStream(buf.toByteArray()))),buf.size());
        calls = 0;
        CheckForwarding.actual.clear();
        Vars.net.handleServerReceived(peer,packet);
        check("filter",in.readUnsignedByte(),calls);
        compare(in,false);
        var body = p.unit();
        check("owner",in.readInt(),body == null ? -1 : body instanceof BlockUnitc u ? u.tile().pos() : body.id);
        check("dock",in.readShort(),body == null || body.dockedType == null ? -1 : body.dockedType.id);
        if (old.isAdded() != in.readBoolean()) throw new AssertionError(context+" old unit added="+old.isAdded());
        if (mode == 1 && body != null) waiting++;
        if (old.isAdded() && !old.isPlayer()) old.update();
        compare(in,true);
        rows++;
    }

    public static void main(String[] args) throws Exception {
        var dir = Path.of(args[0]);
        CheckRoundState.init(dir);
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        var sender = new CheckForwarding.Peer(1);
        Vars.net = CheckForwarding.server(List.of(sender,new CheckForwarding.Peer(2)));
        Vars.netServer.admins.addActionFilter(action -> {
            if (action.type != Administration.ActionType.control)
                throw new AssertionError(context+" wrong action filter");
            filters++;
            calls++;
            return mode != 4;
        });
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("possession.bin"))))) {
            for (var block : Vars.content.blocks()) {
                boolean proxy = block.hasBuilding() && block.newBuilding() instanceof ControlBlock;
                if (in.readBoolean() != proxy) throw new AssertionError("control block "+block.name);
            }
            while (in.available()>0) run(in,sender);
        }
        System.out.println("OK possession build="+Version.buildString()+" blocks="+Vars.content.blocks().size+
            " cases="+rows+" filters="+filters+" forwarded="+forwarded+" retired="+retired+
            " waiting="+waiting+" deferred="+deferred);
    }
}
