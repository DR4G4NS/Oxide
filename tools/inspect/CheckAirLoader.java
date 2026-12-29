import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.blocks.units.UnitCargoLoader.UnitTransportSourceBuild;

/** Run the Manifold's own update on the slot appended by its loader.
 * Entity IDs come from independent generators. Normalize only that field. */
public final class CheckAirLoader {
    static int tick, mode, steps, drones;
    static final Map<String,Integer> errors=new TreeMap<>();
    static void eq(String k,float rust,float jar) {
        if(Float.compare(rust,jar)!=0 && errors.merge(k,1,Integer::sum)<=2)
            System.err.println(mode+" t="+tick+" "+k+" Rust="+rust+" JAR="+jar);
    }
    static final class Wire extends Net {
        UnitTetherBlockSpawnedCallPacket made;
        UnitDespawnCallPacket gone;
        Wire(){super(null);}
        public boolean active(){return true;}
        public boolean server(){return true;}
        public boolean client(){return false;}
        public void send(Object o,boolean reliable){
            if(!reliable)throw new AssertionError("unreliable "+o);
            if(o instanceof UnitTetherBlockSpawnedCallPacket u && made==null && u.tile==Vars.emptyTile)made=u;
            else if(o instanceof UnitDespawnCallPacket d && made!=null && gone==null && d.unit.id==made.id)gone=d;
            else throw new AssertionError("unexpected event "+o);
        }
        void compare(DataInputStream in, Unit drone) throws Exception {
            int id=in.readInt();
            byte[] created=CheckTethers.blob(in), removed=CheckTethers.blob(in);
            if(drone==null || made==null || gone==null || gone.unit!=drone || drone.type.id!=62)
                throw new AssertionError("incomplete pair "+mode+" "+tick);
            int old=drone.id;
            drone.id=made.id=id;
            try{
                var bytes=new ByteArrayOutputStream();
                var out=new Writes(new DataOutputStream(bytes));
                bytes.write(Net.getPacketId(made));
                made.write(out);
                if(!Arrays.equals(created,bytes.toByteArray()))throw new AssertionError("spawn bytes");
                bytes.reset();
                bytes.write(Net.getPacketId(gone));
                gone.write(out);
                if(!Arrays.equals(removed,bytes.toByteArray()))throw new AssertionError("removal bytes");
            }finally{drone.id=old;}
            drones++;
        }
    }

    static void run(DataInputStream in, Wire wire) throws Exception {
        Vars.state=new GameState();
        var r=Vars.state.rules;
        r.unitCapVariable=false;
        Groups.init();
        Groups.resize(-250,-250,820,820);
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        var carrier=Vars.content.unit(24).create(Team.sharded);
        var hold=(Payloadc)carrier;
        var cargo=CheckAirPower.load(281,0,0);
        var b=(UnitTransportSourceBuild)cargo.build;
        hold.addPayload(cargo);
        hold.addPayload(CheckAirPower.load(410,0,0));
        var fuel=Vars.content.liquid(9);
        Time.time=0;
        for(tick=1;tick<=720;tick++){
            b.enabled=in.readBoolean();
            r.unitPayloadUpdate=in.readBoolean();
            r.unitCap=in.readBoolean()?1:0;
            r.bannedUnits.clear();
            if(in.readBoolean())r.bannedUnits.add(Vars.content.unit(62));
            if(in.readBoolean())b.liquids.set(fuel,10f);
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            carrier.set(in.readFloat(),100);
            carrier.vel.setZero();
            wire.made=null;
            wire.gone=null;
            carrier.update();
            Unit u=b.unit;
            eq("progress",in.readFloat(),b.buildProgress);
            eq("liquid",in.readFloat(),b.liquids.get(fuel));
            eq("efficiency",in.readUnsignedByte(),(int)(b.efficiency*255));
            eq("reference",in.readBoolean()?1:0,u==null?0:1);
            boolean created=in.readBoolean();
            eq("spawn",created?1:0,Groups.unit.size());
            if(created) {
                eq("x",in.readFloat(),u.x);
                eq("y",in.readFloat(),u.y);
                eq("rotation",in.readFloat(),u.rotation);
            }
            Groups.unit.update();
            if(!Groups.unit.isEmpty())throw new AssertionError("live orphan "+mode+" "+tick);
            if(created)wire.compare(in,u);
            else if(wire.made!=null || wire.gone!=null)throw new AssertionError("extra pair "+mode+" "+tick);
            steps++;
        }
    }

    public static void main(String[] args) throws Exception {
        CheckAirPower.init();
        var wire=new Wire();
        Vars.net=wire;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"cargo-air.bin"))))){
            for(mode=0;mode<6;mode++)run(in,wire);
            if(in.read()!=-1 || !errors.isEmpty())throw new AssertionError("air loader "+errors);
        }
        System.out.println("OK air loader build="+Version.buildString()+" cases="+mode+" ticks="+steps+" pairs="+drones);
    }
}
