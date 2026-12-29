import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.Groups;
import mindustry.logic.LAccess;
import mindustry.world.Block;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;

/** Cross-check dispatch, including the callbacks inherited unchanged from Building. */
public final class CheckBlockTurns {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static final Set<String> callbacks=new HashSet<>();
    static int blocks,active,gated,steps,retained,enabled,saves;

    static void registry(DataInputStream in)throws Exception{
        for(var block:Vars.content.blocks()){
            String name=in.readUTF();
            int role=in.readUnsignedByte();
            boolean stop=in.readBoolean();
            var owner=block.newBuilding().getClass().getMethod("updateTile").getDeclaringClass();
            int actual=!block.update?0:switch(owner.getSimpleName()){
                case "Building" -> 1;
                case "ConstructBuild" -> 2;
                case "LogicBuild" -> 3;
                case "CoreBuild" -> 4;
                case "LightBuild" -> 5;
                default -> 6;
            };
            if(block.id!=blocks++ || !name.equals(block.name) || role!=actual || stop!=block.noUpdateDisabled)
                throw new AssertionError("role for "+name+"="+role+" vs "+block.name+"="+actual+" ("+owner+")");
            if(block.update){
                callbacks.add(owner.getName());
                active++;
            }
            if(block.noUpdateDisabled)gated++;
        }
        if(in.read()!=-1)throw new AssertionError("trailing inventory");
    }

    static void check(String key,Block block,int tick,double jar,double rust){
        if(jar!=rust && errors.merge(key,1,Integer::sum)<=2)
            System.err.println(key+" "+block+" tick="+tick+" jar="+jar+" oxide="+rust);
    }

    static void site(DataInputStream in,Block block,int current,boolean start)throws Exception{
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        var tile=Vars.world.tile(16,16);
        tile.setBlock(block,Team.sharded,0);
        Vars.world.setGenerating(false);
        var build=(ConstructBuild)tile.build;
        build.updateProximity();
        build.current=Vars.content.block(current);
        build.progress=0.25f;
        for(int tick=0;tick<8;tick++){
            build.enabled=start^((tick/2)%2==1);
            Time.delta=1;
            Time.update();
            Vars.state.updateId++;
            Groups.build.update();
            if(tile.build!=build)throw new AssertionError("site replaced");
            check("added",block,tick,build.isAdded()?1:0,in.readBoolean()?1:0);
            for(var sensor:new LAccess[]{LAccess.efficiency,LAccess.progress,LAccess.breaking})
                check(sensor.name(),block,tick,build.sense(sensor),in.readFloat());
            check("type",block,tick,((Block)build.senseObject(LAccess.building)).id,in.readShort());
            steps++;
            if(build.isAdded())retained++;
            if(build.efficiency>0)enabled++;
            if(tick%2==1){
                int size=in.readInt();
                if(size<2 || size>65536)throw new AssertionError("site size "+size);
                var copy=(ConstructBuild)block.newBuilding().create(block,Team.sharded);
                copy.tile=tile;
                var body=new DataInputStream(new ByteArrayInputStream(in.readNBytes(size)));
                copy.readAll(Reads.get(body),build.version());
                if(body.read()!=-1 || copy.enabled==build.enabled || copy.current!=build.current
                        || copy.progress!=build.progress)throw new AssertionError("site reload "+block);
                check("reload",block,tick,build.efficiency,copy.efficiency);
                check("optional",block,tick,build.optionalEfficiency,copy.optionalEfficiency);
                saves++;
            }
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"block-turns.bin"))))){
            registry(in);
        }
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"site-turns.bin"))))){
            for(int b=5;b<=20;b++)for(int current:new int[]{0,216})for(boolean start:new boolean[]{false,true})
                site(in,Vars.content.block(b),current,start);
            if(in.read()!=-1)throw new AssertionError("trailing sites");
        }
        if(!errors.isEmpty())throw new AssertionError(errors);
        System.out.println("OK block turns build="+Version.buildString()+" blocks="+blocks+" active="+active+
            " callbacks="+callbacks.size()+" disabled="+gated+" steps="+steps+" retained="+retained+
            " enabled="+enabled+" saves="+saves);
    }
}
