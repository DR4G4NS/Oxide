import arc.Core;
import arc.mock.MockApplication;
import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Blocks;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.*;
import mindustry.world.Tile;
import mindustry.world.blocks.ControlBlock;
import mindustry.world.blocks.payloads.PayloadBlock.PayloadBlockBuild;
import mindustry.world.blocks.payloads.UnitPayload;

/** Feed the generated RPC and compare its nested calls, old entity and new owner. */
public final class CheckControlSelect {
    static final int site = 20 << 16 | 21;
    static final ByteArrayOutputStream calls = new ByteArrayOutputStream();
    static final List<Runnable> pending = new ArrayList<>();
    static int cases, filters, selections, spawns, despawns, passengers;
    static boolean filtered;
    static String context;

    static void check(String field, double rust, double jar) {
        if (rust != jar) throw new AssertionError(context+" "+field+" Rust="+rust+" JAR="+jar);
    }

    static void run(DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Vars.state = new GameState();
        Vars.indexer = new BlockIndexer();
        int block = in.readShort(), pilot = in.readShort(), scenario = in.readUnsignedByte(), previous = in.readInt();
        context = "block="+block+" pilot="+pilot+" scenario="+scenario;
        Vars.state.rules.env = scenario == 4 ? 0 : 1;
        Vars.state.rules.possessionAllowed = scenario != 2;
        for (int y=0; y<40; y++) for (int x=0; x<40; x++) Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var team = Team.sharded;
        var peer = new CheckBuildingActions.Peer(1);
        peer.uuid = "select-" + cases;
        var player = peer.player = Player.create();
        player.name = "pilot";
        player.con = peer;
        player.team(team);
        player.id = 1;
        CheckRespawn.core(team,8,8,341);
        var dest = Vars.world.tile(site);
        dest.setBlock(Vars.content.block(block), scenario == 1 ? Team.crux : team, 2);
        var receiver = dest.build;
        receiver.updateProximity();
        receiver.enabled = scenario != 5;
        Unit old;
        if (pilot == -2) {
            var src = Vars.world.tile(29,28);
            src.setBlock(Blocks.duo,team);
            old = ((ControlBlock)src.build).unit();
            old.set(src.build);
        } else {
            old = Vars.content.unit(pilot == -1 ? 35 : pilot).create(team);
            old.spawnedByCore = pilot == -1;
            old.id = previous;
            old.set(scenario == 3 ? 264f : scenario == 5 ? 177f : 163f,166f);
            old.rotation = 67f;
            old.add();
        }
        player.unit(old);
        player.set(old);
        var input = new ByteArrayOutputStream();
        new DataOutputStream(input).writeInt(site);
        var packet = new BuildingControlSelectCallPacket();
        packet.read(new Reads(new DataInputStream(new ByteArrayInputStream(input.toByteArray()))),4);
        filtered = false;
        pending.clear();
        calls.reset();
        Vars.net.handleServerReceived(peer,packet);
        if (filtered != in.readBoolean()) throw new AssertionError(context+" action filter JAR="+filtered);
        var wanted = in.readNBytes(in.readUnsignedShort());
        if (!Arrays.equals(wanted,calls.toByteArray()))
            throw new AssertionError(context+" packets Rust="+HexFormat.of().formatHex(wanted)+" JAR="+HexFormat.of().formatHex(calls.toByteArray()));
        for (Runnable r : List.copyOf(pending)) r.run();
        check("current", in.readShort(), player.dead() ? -1 : player.unit() instanceof BlockUnitc ? -2 : player.unit().type.id);
        if (wanted.length > 0 && !player.dead()) {
            check("new x",in.readFloat(),player.unit().x);
            check("new y",in.readFloat(),player.unit().y);
        }
        if (in.readBoolean() != old.isAdded()) throw new AssertionError(context+" previous still present="+old.isAdded());
        int carried = in.readShort();
        if (receiver.getPayload() instanceof UnitPayload u) {
            check("cargo",carried,u.unit.type.id);
            if (u.unit != old || old.isPlayer() || old.id == previous)
                throw new AssertionError(context+" payload ownership or ID");
            if (receiver instanceof PayloadBlockBuild<?> holder) {
                check("offset x",in.readFloat(),holder.payVector.x);
                check("offset y",in.readFloat(),holder.payVector.y);
                check("rotation",in.readFloat(),holder.payRotation);
            }
            passengers++;
        } else check("empty",carried,-1);
        cases++;
    }

    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]);
        CheckRoundState.init(dir);
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        Core.app = new MockApplication() {
            public void post(Runnable r) { pending.add(r); }
        };
        Vars.net = new Net(null) {
            public boolean active() {return true;}
            public boolean server() {return true;}
            public boolean client() {return false;}
            public void send(Object obj,boolean reliable) {
                if (obj instanceof PlayerSpawnCallPacket) spawns++;
                else if (obj instanceof UnitBuildingControlSelectCallPacket) selections++;
                else if (obj instanceof UnitDespawnCallPacket) despawns++;
                else return;
                if (!reliable) throw new AssertionError(context+" unreliable call");
                Packet packet = (Packet)obj;
                calls.write(Net.getPacketId(packet));
                packet.write(new Writes(new DataOutputStream(calls)));
            }
        };
        Vars.netServer.admins.addActionFilter(a -> {
            if (filtered || a.tile.pos() != site || a.type != Administration.ActionType.buildSelect)
                throw new AssertionError(context+" wrong or repeated action");
            filtered = true;
            filters++;
            return true;
        });
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("select.bin"))))) {
            while (in.available() > 0) run(in);
        }
        System.out.println("OK select build="+Version.buildString()+" cases="+cases+" filters="+filters+" selections="+selections
            +" spawns="+spawns+" despawns="+despawns+" passengers="+passengers);
    }
}
