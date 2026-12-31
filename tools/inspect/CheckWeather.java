import arc.math.Mathf;
import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.content.StatusEffects;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.io.JsonIO;
import mindustry.logic.LExecutor;
import mindustry.type.Weather;
import mindustry.world.meta.Attribute;

/** Replay Oxide's inputs against the real Rules scheduler, privileged
 * instructions, status system, WeatherState updates and generated codecs. */
public final class CheckWeather {
    static final class Clock extends Logic {
        void step(){updateWeather();}
    }
    static final class Reader extends WeatherState {}
    static final Attribute[] attributes={Attribute.spores,Attribute.water,Attribute.light};
    static Clock clock;
    static String label;
    static int cases,ticks,calls,snapshots,reloads,hits,errors;
    static boolean failed;
    static void mismatch(String what){
        if(!failed&&++errors<=48)System.err.println(label+" "+what);
        failed=true;
    }
    static void check(String name,float rust,float jar){
        if(Float.floatToIntBits(rust)!=Float.floatToIntBits(jar))mismatch(name+" Rust="+rust+" JAR="+jar);
    }
    static byte[] write(WeatherState entry,boolean save){
        var out=new ByteArrayOutputStream();
        var writer=Writes.get(new DataOutputStream(out));
        if(save)entry.write(writer);else entry.writeSync(writer);
        return out.toByteArray();
    }
    static void verify(byte[] bytes,WeatherState entry,boolean save)throws Exception{
        byte[] expected=write(entry,save);
        if(!Arrays.equals(bytes,expected)){
            int offset=Arrays.mismatch(bytes,expected);
            mismatch((save?"save":"sync")+" field byte "+offset+" Rust="+Arrays.toString(bytes)+" JAR="+Arrays.toString(expected));
        }
        var stream=new DataInputStream(new ByteArrayInputStream(bytes));
        // The extra decoder is outside Logic.update. Its constructor
        // picks a wind direction before read() replaces the vector.
        long a=Mathf.rand.getState(0),b=Mathf.rand.getState(1);
        var copy=new Reader();
        Mathf.rand.setState(a,b);
        if(save)copy.read(Reads.get(stream));else copy.readSync(Reads.get(stream));
        if(stream.available()!=0||!Arrays.equals(bytes,write(copy,save)))mismatch("readback");
    }
    static void test(DataInputStream in)throws Exception{
        failed=false;
        Groups.clear();
        int id=in.readShort(),mode=in.readUnsignedByte();
        var type=Vars.content.weathers().get(id);
        long seed=in.readLong();
        if(!in.readBoolean())throw new IOException("missing rules");
        Vars.state.rules=JsonIO.read(Rules.class,in.readUTF());
        Unit[] targets=new Unit[in.readUnsignedByte()];
        for(int i=0;i<targets.length;i++){
            var unit=Vars.content.unit(in.readShort()).create(Team.sharded);
            unit.set(128f,128f);
            unit.elevation=in.readFloat();
            Groups.unit.add(unit);
            targets[i]=unit;
        }
        var exec=new LExecutor();
        var weather=CheckLogicControl.obj(type);
        var result=CheckLogicControl.num(0);
        var sense=new LExecutor.SenseWeatherI(weather,result);
        Mathf.rand.setSeed(seed);
        cases++;
        for(int t=1;t<=520;t++){
            label=type.name+" mode="+mode+" t="+t;
            ticks++;
            Time.delta=in.readFloat();
            int control=in.readUnsignedByte();
            for(var u:targets)u.clearStatuses();
            boolean initial=type.isActive();
            clock.step();
            if(control<2)new LExecutor.SetWeatherI(weather,CheckLogicControl.num(control)).run(exec);
            boolean call=in.readBoolean();
            if(call!=(!initial&&type.isActive()))mismatch("createWeather count");
            if(call){
                calls++;
                var packet=new CreateWeatherCallPacket();
                packet.read(Reads.get(in),18);
                packet.handled();
                if(packet.weather!=type)mismatch("wrong weather");
                var current=type.instance();
                if(current!=null){
                    check("windX",packet.windX,current.windVector.x);
                    check("windY",packet.windY,current.windVector.y);
                    check("duration",packet.duration,current.life);
                    check("intensity",Mathf.clamp(packet.intensity),current.intensity);
                }
            }
            long s0=in.readLong(),s1=in.readLong();
            if(s0!=Mathf.rand.getState(0) || s1!=Mathf.rand.getState(1))mismatch("shared stream before units");
            Vars.state.envAttrs.clear();
            Vars.state.envAttrs.add(Vars.state.rules.attributes);
            Groups.weather.each(w->Vars.state.envAttrs.add(w.weather.attrs,w.opacity));
            for(var attr:attributes)check("attribute "+attr,in.readFloat(),Vars.state.envAttrs.get(attr));
            check("schedules",in.readUnsignedByte(),Vars.state.rules.weather.size);
            if(mode!=2&&mode!=3)check("cooldown",in.readFloat(),Vars.state.rules.weather.first().cooldown);
            if(type.isActive())type.instance().update();
            boolean present=in.readBoolean();
            sense.run(exec);
            if(present!=result.bool())mismatch("weathersense");
            if(present){
                byte[] body=in.readNBytes(34);
                if(type.isActive())verify(body,type.instance(),false);
                snapshots++;
                if(in.readBoolean()){
                    int len=in.readInt();
                    if(len!=41||in.readUnsignedByte()!=14||in.readInt()<0)throw new IOException("invalid native entity header");
                    byte[] save=in.readNBytes(len-5);
                    if(type.isActive())verify(save,type.instance(),true);
                    reloads++;
                }
            }
            for(var u:targets){
                check(u.type.name+" vx",in.readFloat(),u.vel.x);
                check(u.type.name+" vy",in.readFloat(),u.vel.y);
                for(var effect:new mindustry.type.StatusEffect[]{StatusEffects.wet,StatusEffects.sporeSlowed}){
                    float duration=u.getDuration(effect);
                    check(u.type.name+" "+effect.name+" h="+u.elevation,in.readFloat(),duration);
                    if(duration>0f)hits++;
                }
            }
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        clock=new Clock();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"weather.bin"))))){
            for(int i=0;i<42;i++)test(in);
            if(in.read()!=-1)throw new IOException("trailing data");
        }
        if(errors!=0)throw new AssertionError(errors+" weather cases failed");
        System.out.println("OK weather build="+Version.buildString()+" cases="+cases+" ticks="+ticks+" calls="+calls+" snapshots="+snapshots+" reloads="+reloads+" hits="+hits);
    }
}
