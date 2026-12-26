import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.*;

/** Vanilla replacement groups, rotation, ownership and occupied bounds. */
public final class CheckReplacement {
    static int pairs,breaks,cases,allowed,errors;
    static final Map<String,Integer> reasons=new LinkedHashMap<>();
    static final Map<String,String> samples=new LinkedHashMap<>();

    static void mismatch(String reason,String ctx) {
        reasons.merge(reason,1,Integer::sum);
        samples.putIfAbsent(reason,ctx);
        errors++;
    }
    static void check(DataInputStream in)throws Exception{
        var old=Vars.content.block(in.readShort());
        var team=Team.get(in.readUnsignedByte());
        Groups.clear();
        Vars.state=new GameState();
        Vars.state.set(GameState.State.playing);
        Vars.indexer=new BlockIndexer();
        var r=Vars.state.rules;
        r.waves=false;
        for(int y=54;y<=82;y++)for(int x=54;x<=82;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var tile=Vars.world.tile(68,68);
        tile.setBlock(old,team,0);
        for(int mode=0;mode<5;mode++){
            r.editor=mode==1;
            r.allowEnvironmentDeconstruct=mode==2;
            r.coreBuildAndConfig=mode==3;
            r.allowEditWorldProcessors=mode==4;
            var jar=Build.validBreak(Team.sharded,68,68);
            if(jar!=in.readBoolean())mismatch("break "+old.name+"="+jar,team+" mode="+mode);
            if(jar)breaks++;
        }
        r.editor=true;
        r.allowEditWorldProcessors=false;
        for(int mode=0;mode<2;mode++){
            r.derelictRepair=mode==1;
            while(true){
                int id=in.readShort();
                if(id==-1)break;
                var next=Vars.content.block(id);
                int x=68+in.readByte(),y=68+in.readByte(),rot=in.readUnsignedByte();
                boolean jar=Build.validPlace(next,Team.sharded,x,y,rot);
                if(jar!=in.readBoolean())mismatch("place "+old.name+"="+jar,team+" next="+next.name+" x="+x+" y="+y+" rot="+rot+" repair="+r.derelictRepair);
                if(jar)allowed++;
                cases++;
            }
        }
    }

    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"replace.bin"))))){
            for(var block:Vars.content.blocks())for(var old:Vars.content.blocks()){
                boolean jar=block.canReplace(old);
                if(jar!=in.readBoolean())mismatch("pair "+block.name+"="+jar,old.name);
                if(jar)pairs++;
            }
            while(in.available()>0)check(in);
        }
        for(var entry:reasons.entrySet()) System.err.println(entry.getKey()+" "+entry.getValue()+" "+samples.get(entry.getKey()));
        if(errors>0)throw new AssertionError("replacement errors="+errors+" pairs="+pairs+" allowed="+allowed+" breaks="+breaks);
        System.out.println("OK replacement build="+Version.buildString()+" pairs="+pairs+" cases="+cases+" allowed="+allowed+" breaks="+breaks);
    }
}
