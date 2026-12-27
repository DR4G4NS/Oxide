import arc.Core;
import arc.struct.StringMap;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import java.util.zip.InflaterInputStream;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.game.MapObjectives.ObjectiveMarker;
import mindustry.io.JsonIO;
import mindustry.logic.*;
import mindustry.net.NetworkIO;

/** Compare the marker table after each program, after a complete SaveIO
 * load, and again after a late join following another map edit. */
public final class CheckMarkers {
    static final List<Integer> keys=new ArrayList<>();
    static int programs,objects,differences;

    static String canonical(ObjectiveMarker m){
        if(m==null)return "<absent>";
        int w=m.world,mini=m.minimap,light=m.light;
        // Visibility indexes are rebuilt in IntMap iteration order on load.
        // Compare membership, independent of each array's slot number.
        m.world=w<0?-1:1;
        m.minimap=mini<0?-1:1;
        m.light=light<0?-1:1;
        String value=JsonIO.json.toJson(m,ObjectiveMarker.class);
        m.world=w;
        m.minimap=mini;
        m.light=light;
        return value;
    }

    static Map<Integer,String> snapshot(MapMarkers table){
        var values=new TreeMap<Integer,String>();
        for(int id:keys){
            var m=table.get(id);
            if(m==null)continue;
            if((m.world>=0 && table.worldMarkers.get(m.world)!=m) ||
               (m.minimap>=0 && table.mapMarkers.get(m.minimap)!=m) ||
               (m.light>=0 && table.lightMarkers.get(m.light)!=m))
                throw new AssertionError("incorrect visibility slot "+id);
            values.put(id,canonical(m));
        }
        if(values.size()!=table.size())throw new AssertionError("unaccounted marker");
        return values;
    }

    static void compare(String label,Map<Integer,String> rust,Map<Integer,String> actual){
        if(!rust.equals(actual)){
            for(int id:keys){
                if(!Objects.equals(rust.get(id),actual.get(id)) && ++differences<=12)
                    System.err.println(label+" marker "+id+" Oxide="+rust.get(id)+" Java="+actual.get(id));
            }
        }
        objects+=actual.size();
    }

    static void program(DataInputStream data)throws Exception{
        var code=data.readUTF();
        var exec=new LExecutor();
        exec.team=Team.sharded;
        exec.privileged=true;
        exec.load(LAssembler.assemble(code,true));
        for(int i=0;i<exec.instructions.length;i++)exec.runOnce();
        var expected=data.readUTF();
        if(!expected.equals(exec.textBuffer.toString()))throw new AssertionError("text "+programs+" Rust="+expected+" Java="+exec.textBuffer);
        var decoded=new MapMarkers();
        try(var raw=new DataInputStream(new ByteArrayInputStream(data.readNBytes(data.readInt())))){
            decoded.read(raw);
            if(raw.read()!=-1)throw new AssertionError("trailing marker data");
        }
        compare("program "+programs,snapshot(decoded),snapshot(Vars.state.markers));
        programs++;
    }

    static void locale(){
        String label=Vars.state.mapLocales.getProperty("beacon");
        if(!"Launch zone Ω".equals(label))throw new AssertionError("locale after load "+label);
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        Path dir=Path.of(args[0]);
        CheckWorldSave.setup(dir);
        Vars.netClient=new NetClient();
        Core.files=new arc.mock.MockFiles();
        Core.settings.put("locale","en");
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        StringMap en=new StringMap();
        en.put("beacon","Launch zone Ω");
        en.put("fallback","Verified");
        Vars.state.mapLocales.put("en",en);
        for(int p=0;p<4;p++)for(int i=-4;i<4;i++)keys.add(100*p+i);
        keys.addAll(List.of(999,9100,9101));
        try(var data=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("markers.bin"))))){
            for(int i=0;i<40;i++)program(data);
            var before=snapshot(Vars.state.markers);
            Vars.state.markers.clear();
            Vars.state.mapLocales.clear();
            CheckWorldSave.load(dir.resolve("markers.msav"));
            locale();
            compare("MSAV",snapshot(Vars.state.markers),before);
            program(data);
            if(data.read()!=-1)throw new AssertionError("trailing programs");
            var after=snapshot(Vars.state.markers);
            Vars.state.markers.clear();
            Vars.state.mapLocales.clear();
            try(var in=new InflaterInputStream(Files.newInputStream(dir.resolve("markers.net")))){
                NetworkIO.loadWorld(in);
            }
            locale();
            compare("join",snapshot(Vars.state.markers),after);
        }
        if(differences>0)throw new AssertionError("differences="+differences);
        System.out.println("OK markers build="+Version.buildString()+" programs="+programs+" objects="+objects+" saved=32 joined=31");
    }
}
