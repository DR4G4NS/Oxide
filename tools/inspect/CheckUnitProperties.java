import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Unit;
import mindustry.io.TypeIO;
import mindustry.logic.*;
import mindustry.type.UnitType;

/** Verify numeric and object properties, shortening, immunity, removal and
 * TypeIO's conditional fields for a persistent dynamic status. */
public final class CheckUnitProperties {
    static final LVar property=new LVar("property"),of=new LVar("target"),value=new LVar("value");
    static final LExecutor.SetPropI instruction=new LExecutor.SetPropI(property,of,value);
    static final Map<String,String> errors=new TreeMap<>();
    static Unit u;
    static int durations,frames,units,teams;
    static void set(Object key,double amount){
        property.setobj(key);
        value.setnum(amount);
        instruction.run(null);
    }
    static void same(String key,double rust,double java){
        if(rust!=java)errors.putIfAbsent(u.type+" "+key,"Rust="+rust+" JAR="+java);
    }
    static void fresh(UnitType type){
        u=type.create(Team.sharded);
        of.setobj(u);
    }
    static void dynamic(DataInputStream in)throws Exception{
        var buffer=new ByteArrayOutputStream();
        var out=new DataOutputStream(buffer);
        out.writeInt(1);
        TypeIO.writeStatus(Writes.get(out),u.applyDynamicStatus());
        var raw=in.readNBytes(in.readInt());
        if(!Arrays.equals(raw,buffer.toByteArray()))
            errors.putIfAbsent(u.type+" dynamic",Arrays.toString(raw)+" vs "+Arrays.toString(buffer.toByteArray()));
        frames++;
    }
    static void test(DataInputStream in,UnitType type)throws Exception{
        if(in.readShort()!=type.id)throw new AssertionError("order "+type);
        fresh(type);
        for(double amount:new double[]{12.25,-1.25,1400}){
            if(type.speed>0f)set(LAccess.speed,amount);
            set(LAccess.armor,amount*2.);
            dynamic(in);
        }
        for(int i:new int[]{2,-1,260,513}){
            set(LAccess.team,i);
            same("team",in.readUnsignedByte(),u.team.id);
            teams++;
        }
        for(Object obj:new Object[]{Team.crux,null,Vars.content.item(0)}){
            property.setobj(LAccess.team);value.setobj(obj);
            instruction.run(null);
            same("team object",in.readUnsignedByte(),u.team.id);
            teams++;
        }
        for(var status:Vars.content.statusEffects()){
            fresh(type);
            for(double seconds:new double[]{3.5,1.25,5,0}){
                set(status,seconds);
                same(status.name+" time",in.readFloat(),u.getDuration(status));
                same(status.name+" sensor",in.readFloat(),u.sense(status));
                durations++;
            }
        }
        units++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"unit-properties.bin"))))){
            for(var type:Vars.content.units())test(in,type);
            if(in.read()!=-1)throw new AssertionError("trailing entity data");
        }
        if(!errors.isEmpty()){
            errors.entrySet().stream().limit(15).forEach(System.err::println);
            throw new AssertionError("divergent unit properties="+errors.size());
        }
        System.out.println("OK unit properties build="+Version.buildString()+" units="+units+" dynamic="+frames+" durations="+durations+" teams="+teams);
    }
}
