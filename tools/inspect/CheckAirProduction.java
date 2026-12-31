import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.GameState;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.blocks.payloads.*;
import mindustry.world.blocks.units.UnitBlock.UnitBuild;
import mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild;

/** A factory uses the carrier's private grid. The spawn RPC names the empty
 * tile, so the same product can remain visible inside the moving factory. */
public final class CheckAirProduction {
    static final Map<String,Integer> errors = new LinkedHashMap<>();
    static int cases,steps,work,active,spawns,saves,tick,separate;
    static String context;
    static void compare(String key,float rust,float jar) {
        if(Float.compare(rust,jar)!=0 && errors.merge(key,1,Integer::sum)<=2)
            System.err.println(context+" t="+tick+" "+key+" Rust="+rust+" JAR="+jar);
    }

    static final class Wire extends Net {
        Unit spawned;
        boolean sent;
        Wire(){ super(null); }
        public boolean active(){ return true; }
        public boolean server(){ return true; }
        public boolean client(){ return false; }
        public void send(Object packet,boolean reliable){
            if(packet instanceof UnitSpawnCallPacket p && !reliable && spawned==null)spawned=p.container.unit;
            else if(packet instanceof UnitBlockSpawnCallPacket p && reliable && spawned!=null &&
                    p.tile==Vars.emptyTile && !sent)sent=true;
            else throw new AssertionError("unexpected event "+packet);
        }
    }

    static int kind(UnitBuild b){return b.payload==null?-1:b.payload.unit.type.id;}

    static void run(DataInputStream in,Wire wire)throws Exception{
        int block=in.readShort(),plan=in.readShort(),input=in.readShort(),mode=in.readUnsignedByte();
        context="block="+block+" plan="+plan+" input="+input+" mode="+mode;
        Vars.state=new GameState();
        Groups.init();
        Groups.resize(-250,-250,820,820);
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        var oct=Vars.content.unit(24).create(Team.sharded);
        var hold=(Payloadc)oct;
        var maker=CheckAirPower.load(block,0,0);
        var b=(UnitBuild)maker.build;
        b.rotation=mode;
        if(b instanceof UnitFactoryBuild f) f.currentPlan=plan;
        else{
            b.payload=new UnitPayload(Vars.content.unit(input).create(Team.sharded));
            b.payVector.set(3,4);
            b.payRotation=27;
        }
        b.progress=in.readFloat();
        int liquid=in.readShort();
        float supply=in.readFloat();
        if(liquid>=0)b.liquids.add(Vars.content.liquid(liquid),supply);
        for(int n=in.readInt();n>0;n--)b.items.add(Vars.content.item(in.readShort()),in.readInt());
        for(var cargo:new BuildPayload[]{maker,CheckAirPower.load(410,0,0)}){
            if(!hold.canPickupPayload(cargo))throw new AssertionError("capacity "+context);
            hold.addPayload(cargo);
        }
        Time.time=0;
        for(tick=0;tick<80;tick++){
            var r=Vars.state.rules;
            r.unitPayloadUpdate=mode!=2 || (tick<3 || tick>=14) && (tick<60 || tick>=68);
            r.unitCapVariable=false;
            r.unitCap=mode==1 && tick<53?0:8;
            b.enabled=mode!=3 || tick>12;
            Time.delta=mode==0?1f:new float[]{1f,.5f,1.5f,.75f,1.25f}[tick%5];
            Time.time+=Time.delta;
            oct.set(100+(tick%40)*.25f,100);
            oct.vel.setZero();
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            wire.spawned=null;
            wire.sent=false;
            oct.update();

            compare("x",in.readFloat(),b.payVector.x);
            compare("y",in.readFloat(),b.payVector.y);
            compare("angle",in.readFloat(),b.payRotation);
            compare("progress",in.readFloat(),b.progress);
            compare("power",in.readFloat(),b.power.status);
            compare("fluid",in.readFloat(),liquid<0?0f:b.liquids.get(Vars.content.liquid(liquid)));
            compare("items",in.readInt(),b.items.total());
            compare("efficiency",in.readUnsignedByte(),(int)(b.efficiency*255));
            compare("ready",in.readBoolean()?1:0,b.shouldConsumePower?1:0);
            compare("product",in.readShort(),kind(b));
            Unit u=b.payload==null?null:b.payload.unit;
            compare("ux",in.readFloat(),u==null?0:u.x);
            compare("uy",in.readFloat(),u==null?0:u.y);
            compare("heading",in.readFloat(),u==null?0:u.rotation);
            compare("alive",in.readUnsignedByte(),Groups.unit.size());
            compare("frames",in.readBoolean()?1:0,wire.sent?1:0);
            if(Groups.unit.size()>1 || Groups.unit.size()==1 && Groups.unit.first()!=u ||
                wire.sent!=(wire.spawned!=null) || wire.sent && wire.spawned!=u)
                throw new AssertionError("multiple outputs "+context);
            if(tick%10==9){
                var raw=new DataInputStream(new ByteArrayInputStream(in.readNBytes(in.readInt())));
                Payload p=Payload.read(Reads.get(raw));
                if(!(p instanceof BuildPayload held) || raw.read()!=-1 || held.block()!=maker.block())
                    throw new AssertionError("factory body "+context);
                UnitBuild saved=(UnitBuild)held.build;
                compare("saved unit",kind(saved),kind(b));
                compare("saved items",saved.items.total(),b.items.total());
                compare("saved progress",saved.progress,b.progress);
                compare("saved x",saved.payVector.x,b.payVector.x);
                compare("saved y",saved.payVector.y,b.payVector.y);
                if(u!=null && u.isAdded()){
                    // Native payload records have no reference to Groups.unit.
                    if(saved.payload==null || saved.payload.unit==u || saved.payload.unit.isAdded())
                        throw new AssertionError("expected separate payload in a cold read");
                    separate++;
                }
                saves++;
            }
            if(b.efficiency>0)work++;
            if(Groups.unit.size()>0)active++;
            if(wire.sent)spawns++;
            steps++;
        }
        cases++;
    }

    static void check(Path dir)throws Exception{
        var old=Vars.net;
        var wire=new Wire();
        Vars.net=wire;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("air-making.bin"))))){
            while(in.available()>0)run(in,wire);
        }finally{
            Vars.net=old;
        }
        System.out.println("Air production cases="+cases+" steps="+steps+" work="+work+
            " active="+active+" spawns="+spawns+" saves="+saves+" separate="+separate);
        if(cases!=120 || steps!=9600 || work!=1202 || active!=3558 || spawns!=1162 || saves!=960 || separate!=397 ||
            !errors.isEmpty())throw new AssertionError("factory differences "+errors);
    }
    public static void main(String[] args)throws Exception{
        CheckAirPower.init();
        check(Path.of(args[0]));
    }
}
