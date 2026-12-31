import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.ai.types.FlyingAI;
import mindustry.content.UnitTypes;
import mindustry.core.GameState;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;
import mindustry.world.meta.BlockFlag;

/** Replay registrations, removals and reverse order placements at equal
 * distance. Compare the team registry and the two BlockIndexer queries. */
final class CheckCoreChoices {
    static final Map<String,Integer> differences = new TreeMap<>();
    static int records, absent;
    static void compare(DataInputStream in,String key,String where,Teamc result)throws IOException {
        int rust=in.readInt(), jar=result==null?-1:((Building)result).pos();
        records++;
        if(jar==-1)absent++;
        if(jar!=rust && differences.merge(key,1,Integer::sum)<=3)
            System.err.println(where+" "+key+" Rust="+rust+" JAR="+jar);
    }

    static void run(String dir)throws Exception {
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(dir,"wave-choices.bin"))))){
            int layouts=in.readUnsignedByte();
            for(int i=0;i<layouts;i++){
                Groups.clear();
                Vars.state=new GameState();
                Vars.state.rules.defaultTeam=Team.get(3);
                Vars.state.rules.waves=true;
                Vars.state.rules.waveTeam=Team.crux;
                Vars.indexer=new BlockIndexer();
                for(int y=0;y<40;y++)for(int x=0;x<40;x++)
                    Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
                var ai=new FlyingAI();
                int edits=in.readUnsignedByte();
                for(int step=0;step<edits;step++){
                    Tile tile=Vars.world.tile(in.readInt());
                    var block=Vars.content.block(in.readShort());
                    var owner=Team.get(in.readUnsignedByte());
                    if(tile.build!=null)Vars.indexer.removeIndex(tile);
                    tile.setBlock(block,owner,0);
                    if(tile.build!=null){
                        if(tile.build instanceof CoreBuild core)Vars.state.teams.registerCore(core);
                        else tile.build.enabled=false;
                        Vars.indexer.addIndex(tile);
                    }
                    sample(in,ai,"layout="+i+" step="+step);
                }
            }
            if(in.read()!=-1 || records!=5440 || absent!=1636)throw new AssertionError("target coverage changed");
        }
        System.out.println("Core choices records="+records+" absent="+absent);
        if(!differences.isEmpty())throw new AssertionError("different core choices "+differences);
    }

    static void sample(DataInputStream in,FlyingAI ai,String label)throws IOException{
        Vars.state.teams.updateTeamStats();
        for(boolean capture:new boolean[]{false,true}){
            Vars.state.rules.coreCapture=capture;
            String where=label+" capture="+capture;
            for(int id:new int[]{2,5}){
                Team team=Team.get(id);
                ai.unit(UnitTypes.flare.create(team));
                String here=where+" team="+id;
                compare(in,"enemy",here,Vars.state.teams.closestEnemyCore(160,160,team));
                compare(in,"own",here,Vars.state.teams.closestCore(160,160,team));
                compare(in,"flag",here,ai.targetFlag(160,160,BlockFlag.core,true));
                compare(in,"active",here,ai.targetFlagActive(160,160,BlockFlag.drill,true));
            }
            for(int id:new int[]{1,3})
                compare(in,"mining",where+" team="+id,Vars.state.teams.closestCore(160,160,Team.get(id)));
        }
    }

    static void saved(Path dir)throws Exception{
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("saved-choices.bin"))))){
            for(int i=0;i<4;i++){
                CheckWorldSave.load(dir.resolve("choices-"+i+".msav"));
                CheckCampaign.stopPathfinder();
                sample(in,new FlyingAI(),"save="+i);
            }
            if(in.read()!=-1 || records!=80)throw new AssertionError("saved target coverage changed");
        }
        System.out.println("Saved choices MSAV=4 records="+records+" absent="+absent);
        if(!differences.isEmpty())throw new AssertionError("different saved choices "+differences);
    }
}
