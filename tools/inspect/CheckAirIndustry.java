import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;

/** Carry one stocked building at a time, with and without onboard power.
 * Drive the same attached graph and subclass update as a live payload. */
public final class CheckAirIndustry {
    static int id,mode,tick,cases,steps,active;
    static void compare(String key,float rust,float jar){
        if(Math.abs(rust-jar)>0.00001f || !Float.isFinite(jar)){
            CheckIdleFlight.diff(key,rust,jar);
        }
    }

    static void run(DataInputStream in)throws Exception{
        Vars.state=new GameState();
        Vars.state.rules.unitPayloadUpdate=true;
        Groups.init();
        Groups.resize(-250,-250,820,820);
        Vars.indexer=new BlockIndexer();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        var carrier=Vars.content.unit(54).create(Team.sharded);
        var hold=(Payloadc)carrier;
        Mathf.rand.setSeed(1111);
        var cargo=CheckIdleFlight.load(in.readNBytes(in.readInt()));
        var b=cargo.build;
        if(!hold.canPickupPayload(cargo) || !b.canPickup())throw new AssertionError("capacity "+id);
        hold.addPayload(cargo);
        if(mode>0){
            var power=CheckAirPower.load(410,0,0);
            if(!hold.canPickupPayload(power))throw new AssertionError("grid "+id);
            hold.addPayload(power);
        }
        Time.clear();
        Time.time=0;
        for(tick=1;tick<=240;tick++){
            CheckIdleFlight.tick=tick;
            Time.delta=new float[]{1f,.5f,1.5f,.75f,1.25f}[(tick-1)%5];
            Time.time+=Time.delta;
            Vars.state.updateId++;
            carrier.set(120,100);
            carrier.vel.setZero();
            b.enabled=mode!=2 || tick<31 || tick>65;
            carrier.update();
            if(hold.payloads().first()!=cargo || b.dead)throw new AssertionError("lost "+id+" "+tick);
            float power=in.readFloat();
            boolean ready=in.readBoolean();
            if(b.power!=null)compare("power",power,b.power.status);
            if(b.block.consPower!=null && b.shouldConsumePower!=ready)
                CheckIdleFlight.diff("request",ready,b.shouldConsumePower);
            compare("efficiency",in.readUnsignedByte(),(int)(b.efficiency*255));
            compare("optional",in.readUnsignedByte(),(int)(b.optionalEfficiency*255));
            for(int i=0;i<22;i++)compare("item"+i,in.readInt(),b.items==null?0:b.items.get(i));
            for(int i=0;i<11;i++)compare("liquid"+i,in.readFloat(),b.liquids==null?0:b.liquids.get(Vars.content.liquid(i)));
            if(tick==1 || tick%60==0 && tick!=180)CheckIdleFlight.compare(in.readNBytes(in.readInt()),cargo);
            if((int)(255*b.efficiency)>0)active++;
            steps++;
        }
        cases++;
    }

    public static void main(String[] args)throws Exception{
        CheckAirPower.init();
        var path=Path.of(args[0],"industry-flight.bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            while(in.available()>0){
                CheckIdleFlight.id=id=in.readShort();
                CheckIdleFlight.mode=mode=in.readUnsignedByte();
                try{run(in);}catch(Throwable e){throw new AssertionError("id="+id+" mode="+mode+" t="+tick,e);}
            }
        }
        if(cases!=195 || steps!=46800 || active!=19940 || CheckIdleFlight.saves!=780)
            throw new AssertionError("industry coverage "+cases+" "+steps+" "+active+" "+CheckIdleFlight.saves);
        System.out.println("OK air industry build="+Version.buildString()+" cases="+cases+" steps="+steps+" active="+active+" saves="+CheckIdleFlight.saves);
        if(!CheckIdleFlight.totals.isEmpty())throw new AssertionError("industry "+CheckIdleFlight.totals);
    }
}
