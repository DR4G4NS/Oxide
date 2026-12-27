import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Blocks;
import mindustry.core.GameState;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.*;
import mindustry.world.blocks.storage.StorageBlock.StorageBuild;

/** Use the game's own proximity graph, shared ItemModules and team changes. */
public final class CheckCoreStorage {
    static int cases,moved,bodies,items;
    static final Map<String,Integer> failures=new LinkedHashMap<>();
    static String context;
    static void same(String name,int rust,int jar){
        if(rust==jar)return;
        if(!failures.containsKey(name))System.err.println(context+" "+name+" Rust="+rust+" JAR="+jar);
        failures.merge(name,1,Integer::sum);
    }

    static Building put(int x,int y,Block block,Team team){
        var t=Vars.world.tile(x,y);
        t.setBlock(block,team,0);
        return t.build;
    }

    static void stock(DataInputStream in,Building b)throws IOException{
        for(var item:Vars.content.items())b.items.set(item,in.readInt());
    }

    static void snapshot(DataInputStream in,Building[] stores,String phase)throws IOException{
        for(Team t:new Team[]{Team.sharded,Team.crux}){
            var core=t.core();
            String label=phase+" "+t+" ";
            same(label+"cores",in.readInt(),t.cores().size);
            same(label+"primary",in.readInt(),core==null?-1:core.pos());
            same(label+"capacity",in.readInt(),core==null?0:core.storageCapacity);
            for(var item:Vars.content.items()){
                same(label+"stock",in.readInt(),core==null?0:core.items.get(item));
                items++;
            }
        }
        for(int i=0;i<stores.length;i++){
            var b=(StorageBuild)stores[i];
            String label=phase+" "+i+" ";
            same(label+"link",in.readBoolean()?1:0,b.linkedCore==null?0:1);
            var bytes=new ByteArrayOutputStream();
            b.writeSync(Writes.get(new DataOutputStream(bytes)));
            var rust=in.readNBytes(in.readInt());
            var jar=bytes.toByteArray();
            same(label+"body",-1,Arrays.mismatch(rust,jar));
            bodies++;
        }
    }

    static void run(DataInputStream in)throws IOException{
        var block=Vars.content.block(in.readShort());
        Team team=Team.get(in.readUnsignedByte()),other=Team.get(3-team.id);
        int mode=in.readUnsignedByte();
        boolean ally=(mode&1)!=0,dest=(mode&2)!=0,move=(mode&4)!=0,first=(mode&16)!=0;
        context=block.name+" owner="+team+" layout="+mode;
        Vars.world.setGenerating(true);
        Groups.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.state.set(GameState.State.playing);
        Vars.state.rules.waves=false;
        Vars.state.rules.canGameOver=false;
        for(int y=0;y<144;y++)for(int x=0;x<144;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Vars.world.setGenerating(false);
        if(ally && !first)put(85,83,Blocks.coreShard,team);
        if(dest)put(26,45,Blocks.coreFoundation,other);
        var stores=new Building[]{
            put(40+block.size/2+1,40,Blocks.container,team),
            put(40,40-(block.size-1)/2-2,Blocks.vault,team),
            put(40,40+block.size/2+2,Blocks.vault,other)
        };
        for(var b:stores)stock(in,b);
        if(ally && !first)stock(in,team.core());
        if(dest)stock(in,other.core());
        var core=put(40,40,block,team);
        if(ally && first)put(85,83,Blocks.coreShard,team);
        snapshot(in,stores,"joined");
        stock(in,core);
        if(move){
            core.changeTeam(other);
            moved++;
        }else{
            core.tile.remove();
        }
        snapshot(in,stores,"split");
        if(move){
            for(var item:Vars.content.items())core.items.remove(item,117);
            snapshot(in,stores,"withdraw");
        }
        cases++;
    }

    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        var path=Path.of(args[0],"storage-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            while(in.available()>0)run(in);
        }
        if(!failures.isEmpty())throw new AssertionError(failures);
        System.out.println("OK core storage build="+Version.buildString()+" cases="+cases
            +" moved="+moved+" items="+items+" bodies="+bodies);
    }
}
