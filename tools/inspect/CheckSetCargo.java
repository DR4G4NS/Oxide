import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.core.Version;
import mindustry.ctype.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.Block;
import mindustry.world.blocks.payloads.*;

public final class CheckSetCargo {
    static final LVar key=new LVar("key"),of=new LVar("unit"),value=new LVar("load");
    static final LExecutor.SetPropI command=new LExecutor.SetPropI(key,of,value);
    static final Map<String,String> errors=new TreeMap<>();
    static int attempts,added,builds,units,removed;
    static void set(Object content){
        value.setobj(content);
        command.run(null);
    }
    static void compare(DataInputStream in,Unit carrier,UnlockableContent content)throws Exception{
        Payloadc hold=(Payloadc)carrier;
        var prev=hold.payloads().size;
        set(content);
        boolean accepted=hold.payloads().size>prev;
        boolean rust=in.readBoolean();
        if(accepted!=rust)errors.putIfAbsent(content.name,"carrier="+carrier.type+" preloaded="+prev+" JAR="+accepted);
        attempts++;
        if(accepted){
            added++;
            if(content instanceof Block)builds++;else units++;
        }
        int count=in.readUnsignedByte();
        if(count!=hold.payloads().size)errors.putIfAbsent(content.name,"count="+count+" expected="+hold.payloads().size);
        float area=in.readFloat();
        if(area!=hold.payloadUsed())errors.putIfAbsent(content.name,"area="+area+" expected="+hold.payloadUsed());
        if(in.readFloat()!=carrier.sense(content))errors.putIfAbsent(content.name,"sensor mismatch");
        if(rust){
            var bytes=new ByteArrayInputStream(in.readNBytes(in.readInt()));
            try{
                Payload loaded=Payload.read(arc.util.io.Reads.get(new DataInputStream(bytes)));
                Object type=loaded instanceof UnitPayload p?p.unit.type:((BuildPayload)loaded).block();
                if(type!=content || bytes.available()!=0)errors.putIfAbsent(content.name,"unread body "+bytes.available());
            }catch(Exception ex){errors.putIfAbsent(content.name,ex.toString());}
        }
        float before=hold.payloads().size;
        set(null);
        if(hold.payloads().size<before)removed++;
        if(in.readUnsignedByte()!=hold.payloads().size)errors.putIfAbsent(content.name,"pop mismatch");
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        key.setobj(LAccess.payloadType);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"cargo-properties.bin"))))){
            for(int kind:new int[]{22,23,24,52,54,58,59,60}){
                Unit carrier=Vars.content.unit(kind).create(Team.sharded);
                of.setobj(carrier);
                for(int mode=0;mode<2;mode++){
                    for(int target:new int[]{1,6}){
                        for(var ref:Vars.content.getBy(ContentType.all[target])){
                            var hold=(Payloadc)carrier;
                            hold.payloads().clear();
                            if(mode==1)set(Blocks.copperWall);
                            compare(in,carrier,(UnlockableContent)ref);
                        }
                    }
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing cargo bytes");
        }
        errors.entrySet().stream().limit(30).forEach(System.err::println);
        if(!errors.isEmpty())throw new AssertionError("mismatches="+errors.size()+" accepted="+added+" buildings="+builds+" units="+units);
        System.out.println("OK set cargo build="+Version.buildString()+" attempts="+attempts+" added="+added+" buildings="+builds+" units="+units+" removed="+removed);
    }
}
