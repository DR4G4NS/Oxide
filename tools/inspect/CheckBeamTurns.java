import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.power.PowerGraph;

/** Compare the first transfer when two beam nodes join a diode's ports. */
public final class CheckBeamTurns {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int trial,tick,frames,first,charged,links;

    static void check(String field,float actual,float rust){
        if(Float.compare(actual,rust)!=0 && errors.merge(field,1,Integer::sum)<=2)
            System.err.println("case="+trial+" tick="+tick+" "+field+" jar="+actual+" oxide="+rust);
    }

    static void replay(DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        Vars.state=new GameState();
        Vars.state.rules.waves=false;
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(40,40).fill();
        Groups.resize(-48,-48,416,416);
        var sites=new Building[5];
        for(int i=0;i<sites.length;i++){
            int j=in.readUnsignedByte();
            var t=Vars.world.tile(in.readInt());
            t.setBlock(Vars.content.block(in.readShort()),Team.sharded,in.readUnsignedByte());
            sites[j]=t.build;
        }
        Vars.world.setGenerating(false);
        for(var site:sites){
            site.updateProximity();
            if(site.power!=null)new PowerGraph(true).add(site);
        }
        sites[3].power.status=1;
        sites[4].power.status=0;
        for(tick=0;tick<16;tick++){
            Time.delta=1;
            Time.time=tick+1;
            Time.setInternalTime(Time.time);
            Vars.state.tick=Time.time;
            Vars.state.updateId=trial*16+tick+1;
            for(var site:sites)if(site.power!=null)site.power.graph.update();
            Groups.build.update();
            check("source",sites[3].power.status,in.readFloat());
            check("target",sites[4].power.status,in.readFloat());
            if(sites[4].power.status>0){
                if(tick==0)first++;
                charged++;
            }
            for(int i=0;i<2;i++){
                var adjacent=sites[i].power.links;
                int n=in.readUnsignedByte();
                check("link count",adjacent.size,n);
                for(int j=0;j<n;j++)check("destination",j<adjacent.size?adjacent.get(j):-1,in.readInt());
                links+=adjacent.size;
            }
            frames++;
        }
    }

    public static void main(String[]args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(
                Path.of(args[0],"beam-turns.bin"))))){
            for(trial=0;trial<96;trial++)replay(in);
            if(in.read()!=-1)throw new AssertionError("trailing data");
        }
        if(!errors.isEmpty())throw new AssertionError(errors);
        System.out.println("OK beam turns build="+Version.buildString()+" layouts="+trial+
            " steps="+frames+" first="+first+" charged="+charged+" links="+links);
    }
}
