import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.GameState;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.payloads.*;

/** Every pickup candidate begins with the same saved body on both sides.
 * Read a snapshot back through the JAR before comparing the common and
 * subclass bytes. Some native defaults canonicalize on the first read. */
public final class CheckIdleFlight {
    static final Map<String,Set<Integer>> kinds=new TreeMap<>();
    static final Map<String,Integer> totals=new TreeMap<>();
    static int id,mode,tick,cases,steps,saves;

    static void diff(String key,Object rust,Object jar) {
        if(kinds.computeIfAbsent(key,k->new TreeSet<>()).add(id))
            System.err.println(id+" "+Vars.content.block(id)+" mode="+mode+" t="+tick+" "+key+" Rust="+rust+" JAR="+jar);
        totals.merge(key,1,Integer::sum);
    }

    static BuildPayload load(byte[] data)throws Exception {
        try(var source=new DataInputStream(new ByteArrayInputStream(data))) {
            Payload p=Payload.read(Reads.get(source));
            if(!(p instanceof BuildPayload held) || held.block().id!=id || source.read()!=-1)
                throw new AssertionError("framing "+id);
            return held;
        }
    }

    static byte[] write(BuildPayload p) {
        var buf=new ByteArrayOutputStream();
        Payload.write(p,Writes.get(new DataOutputStream(buf)));
        return buf.toByteArray();
    }

    static void compare(byte[] rust,BuildPayload payload)throws Exception {
        var a=write(load(rust));
        var b=write(load(write(payload)));
        int at=Arrays.mismatch(a,b);
        if(at!=-1)diff("bytes",at+" "+HexFormat.of().formatHex(a,at,Math.min(a.length,at+14)),
            at+" "+HexFormat.of().formatHex(b,at,Math.min(b.length,at+14)));
        saves++;
    }

    static void run(DataInputStream in)throws Exception {
        Vars.state=new GameState();
        Groups.init();
        Groups.resize(-250,-250,820,820);
        Vars.indexer=new BlockIndexer();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        var carrier=Vars.content.unit(Vars.content.block(id).size==6?54:24).create(Team.sharded);
        var hold=(Payloadc)carrier;
        var cargo=load(in.readNBytes(in.readInt()));
        var b=cargo.build;
        if(!hold.canPickupPayload(cargo) || !b.canPickup())diff("eligibility",true,false);
        hold.addPayload(cargo);
        if(mode>0){
            var power=CheckAirPower.load(410,0,0);
            if(!hold.canPickupPayload(power))diff("power-load",true,false);
            hold.addPayload(power);
        }
        Time.time=0;
        for(tick=0;tick<24;tick++){
            Time.delta=new float[]{1f,.75f,1.25f,1.5f,.5f}[tick%5];
            Time.time+=Time.delta;
            Vars.state.rules.unitPayloadUpdate=mode!=2 || tick>=6;
            b.enabled=mode!=2 || tick<6 || tick>=12;
            carrier.set(100,100);
            carrier.vel.setZero();
            carrier.update();
            float power=in.readFloat();
            var ready=in.readBoolean();
            int work=in.readUnsignedByte(), extra=in.readUnsignedByte();
            if(b.power!=null && b.power.status!=power)diff("power",power,b.power.status);
            if(b.block.consPower!=null && b.shouldConsumePower!=ready)diff("request",ready,b.shouldConsumePower);
            if(work!=(int)(b.efficiency*255))diff("base",work,b.efficiency);
            if(extra!=(int)(b.optionalEfficiency*255))diff("optional",extra,b.optionalEfficiency);
            if(tick==0 || tick==1 || tick==6 || tick==12 || tick==23)compare(in.readNBytes(in.readInt()),cargo);
            steps++;
        }
        cases++;
    }
    static void check(Path dir)throws Exception{
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("air-catalog.bin"))))){
            while(in.available()>0){
                id=in.readShort();
                mode=in.readUnsignedByte();
                try{run(in);}catch(Throwable e){throw new AssertionError("flight id="+id+" "+Vars.content.block(id)+" mode="+mode+" tick="+tick,e);}
            }
        }
        System.out.println("Air catalog cases="+cases+" steps="+steps+" saves="+saves);
        for(var entry:kinds.entrySet())System.out.println(entry.getKey()+" "+entry.getValue());
        if(cases!=709 || steps!=17016 || saves!=3545 || !totals.isEmpty())throw new AssertionError("air differences "+totals);
    }
    public static void main(String[] args)throws Exception{
        CheckAirPower.init();
        check(Path.of(args[0]));
    }
}
