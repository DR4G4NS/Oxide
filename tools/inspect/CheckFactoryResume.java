import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.entities.EntityCollisions;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.BuildPayload;
import mindustry.world.blocks.units.UnitBlock.UnitBuild;

/** Compare an airborne factory landed before or after a native restart. */
public final class CheckFactoryResume {
    static final Map<String,Integer> errors = new LinkedHashMap<>();
    static int ticks, retained, shared, spawns, doubles, exits, rekeys, blocked;
    static String where;
    static void check(String name, float expected, float actual) {
        if (expected != actual && errors.merge(name, 1, Integer::sum) <= 4)
            System.err.println(where+" "+name+" Rust="+expected+" JAR="+actual);
    }

    static class Events extends Net {
        int emitted;
        Events(){ super(null); }
        public boolean active(){return true;}
        public boolean server(){return true;}
        public boolean client(){return false;}
        public void send(Object packet,boolean reliable) {
            int bit = packet instanceof UnitSpawnCallPacket && !reliable ? 1
                : packet instanceof UnitBlockSpawnCallPacket && reliable ? 2 : 0;
            if ((bit & emitted) != 0) throw new AssertionError("duplicate "+packet);
            emitted |= bit;
        }
    }

    static void run(Path dir, DataInputStream in, int type, boolean active, boolean land) throws Exception {
        Vars.net = new Net(null);
        Vars.logic.reset();
        CheckWorldSave.load(dir.resolve("factory-"+type+"-"+active+".msav"));
        CheckCampaign.stopPathfinder();
        var wire = new Events();
        Vars.net = wire;
        var oct = Objects.requireNonNull(Groups.unit.find(u -> u.type.id == 24));
        var hold = ((Payloadc)oct).payloads();
        var cargo = (BuildPayload)hold.first();
        var factory = (UnitBuild)cargo.build;
        if (Groups.unit.size() != (active ? 2 : 1) || factory.payload.unit.isAdded()
                || !Vars.state.rules.unitPayloadUpdate || Vars.state.rules.unitCapVariable)
            throw new AssertionError("incorrect native setup "+type+" "+active);
        Unit first = null;
        for (int tick=0;tick<16;tick++) {
            where = "type="+type+" active="+active+" land="+land+" tick="+tick;
            Vars.state.rules.unitCap = tick >= 8 ? 4 : 1;
            if (tick == 12) first.x = 64;
            if (land && tick == 4) {
                hold.clear();
                cargo.place(Vars.world.tile(22,16));
            }
            Time.delta = 1f;
            Time.time = tick+1;
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            wire.emitted = 0;
            if (land && tick>=4) factory.update();
            else {
                oct.set(128,128);
                oct.vel.setZero();
                oct.update();
            }
            var units = new ArrayList<Unit>();
            for (var u : Groups.unit) if (u.type.id == type) units.add(u);
            if (first == null) first = units.get(0);
            if (units.get(0) != first) throw new AssertionError("replaced original "+where);
            var product = factory.payload == null ? null : factory.payload.unit;
            int count = in.readUnsignedByte();
            check("count",count,units.size());
            check("payload",in.readBoolean()?1:0,product == null ? 0 : 1);
            check("shared",in.readBoolean()?1:0,units.contains(product) ? 1 : 0);
            check("spawns",in.readUnsignedByte(),wire.emitted);
            check("passenger x",in.readFloat(),product == null ? -1 : product.x);
            for (int i=0;i<count;i++) check("x",in.readFloat(),i<units.size()?units.get(i).x:-1);
            ticks++;
            if (product != null) retained++;
            if (units.contains(product)) shared++;
            if (wire.emitted != 0) spawns++;
            if (units.size()==2) doubles++;
        }
    }

    // A transfer to a belt and removal of the old building both call
    // UnitPayload.dump. A pilot dropping the same passenger uses dropUnit.
    static void handoff(Path dir, DataInputStream in, int type, int route) throws Exception {
        Vars.net = new Net(null);
        Vars.logic.reset();
        CheckWorldSave.load(dir.resolve("factory-"+type+"-false.msav"));
        CheckCampaign.stopPathfinder();
        var wire = new Events();
        Vars.net = wire;
        Vars.netServer = new mindustry.core.NetServer();
        var oct = Objects.requireNonNull(Groups.unit.find(u -> u.type.id == 24));
        var holder = (Payloadc)oct;
        var cargo = (BuildPayload)holder.payloads().first();
        var factory = (UnitBuild)cargo.build;
        where = "handoff type="+type+" route="+route;
        Vars.state.rules.unitCap=1;
        Time.delta=Time.time=1f;
        Time.setInternalTime(1);
        Vars.state.teams.updateTeamStats();
        oct.update();
        Unit body=factory.payload.unit;
        int original=body.id;
        if (!body.isAdded()) throw new AssertionError(where+" missing output");
        holder.payloads().clear();
        Tile start=Vars.world.tile(22,16), next=Vars.world.tile(25,16);
        if (route==1) next.setBlock(Vars.content.block(398),oct.team,0);
        cargo.place(start);
        wire.emitted=0;
        Groups.unit.updatePhysics();
        Vars.state.teams.updateTeamStats();
        factory.update();
        if (route!=1 && (factory.payload==null || body!=factory.payload.unit))
            throw new AssertionError(where+" lost reference");
        Vars.state.rules.unitCap=4;
        Groups.unit.updatePhysics();
        Vars.state.teams.updateTeamStats();
        boolean holding=false;
        if (route==0) {
            start.remove();
        } else if (route==1) {
            if (next.build.getPayload()==null) throw new AssertionError(where+" no belt payload");
            for (int t=2;t<=48;t++) {
                Time.time=t;
                Time.setInternalTime(t);
                Groups.unit.updatePhysics();
                next.build.update();
            }
            holding=next.build.getPayload()!=null;
        } else {
            oct.set(176,128);
            mindustry.input.InputHandler.pickedBuildPayload(oct,factory,false);
            if (!holder.hasPayload()) throw new AssertionError(where+" pickup");
            oct.set(104,128);
            oct.vel.setZero();
            oct.update();
            if (body.x!=104 || body.y!=128) throw new AssertionError(where+" position "+body.x+" "+body.y);
            if (!holder.dropLastPayload()) throw new AssertionError(where+" failed drop");
            holding=holder.hasPayload();
        }
        if (Groups.unit.size()!=2 || !body.isAdded() || Groups.unit.find(u -> u.type.id==type)!=body)
            throw new AssertionError(where+" extra or lost body");
        check("retained",in.readBoolean()?1:0,holding?1:0);
        check("id changed",in.readBoolean()?1:0,original!=body.id?1:0);
        if (route!=2) check("position",in.readFloat(),body.x);
        else if (!body.within(104,128,2f)) throw new AssertionError(where+" missed drop");
        exits++;
        if (original!=body.id) rekeys++;
        if (holding) blocked++;
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        var dir = Path.of(args[0]);
        CheckWorldSave.setup(dir);
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        Vars.collisions = new EntityCollisions();
        Vars.emptyTile = new Tile(Short.MAX_VALUE-20,Short.MAX_VALUE-20);
        try (var in = new DataInputStream(Files.newInputStream(dir.resolve("factory-land.bin")))) {
            for (int kind : new int[]{0,15}) for (boolean active : new boolean[]{false,true})
                for (boolean land : new boolean[]{false,true}) run(dir,in,kind,active,land);
            for (int type : new int[]{0,15}) for (int route=0;route<3;route++)
                handoff(dir,in,type,route);
            if (in.read()!=-1) throw new AssertionError("trailing observations");
        }
        if (!errors.isEmpty()) throw new AssertionError("landing differences "+errors);
        System.out.println("OK factory resume build="+Version.buildString()+" ticks="+ticks+
            " retained="+retained+" shared="+shared+" spawns="+spawns+" doubles="+doubles+
            " exits="+exits+" rekeys="+rekeys+" blocked="+blocked);
    }
}
