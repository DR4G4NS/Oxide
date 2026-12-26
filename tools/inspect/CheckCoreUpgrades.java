import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.*;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** A core changes class during BeginPlace, before another unit tick. */
public final class CheckCoreUpgrades {
    static int cases,granted,removable;
    static String context;
    static Map<String,Integer> failures=new LinkedHashMap<>();
    static void check(String field,double oxide,double jar){
        if(oxide==jar)return;
        if(!failures.containsKey(field))System.err.println(context+" "+field+" Oxide="+oxide+" JAR="+jar);
        failures.merge(field,1,Integer::sum);
    }

    static void place(int x,int y,Block block,Team team){
        Tile tile=Vars.world.tile(x,y);
        tile.setBlock(block,team,0);
        tile.build.onProximityUpdate();
        Vars.indexer.addIndex(tile);
    }

    static void row(DataInputStream in)throws Exception{
        var base=Vars.content.block(in.readShort());
        var next=Vars.content.block(in.readShort());
        var team=Team.get(in.readUnsignedByte());
        int mode=in.readUnsignedByte(),starting=in.readInt();
        context=team+" "+base+" to "+next+" mode="+mode;
        Vars.world.setGenerating(true);
        Groups.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.state.set(GameState.State.playing);
        var r=Vars.state.rules;
        r.waves=false;
        r.enemyCoreBuildRadius=0;
        r.canGameOver=false;
        r.planet=base.id<342?Planets.serpulo:Planets.erekir;
        r.env=r.planet.defaultEnv;
        r.buildCostMultiplier=mode==3?1.25f:mode==9?0.25f:1;
        r.infiniteResources=mode==4;
        r.coreBuildAndConfig=mode==2||mode==6||mode==8;
        int floor=base.id>=342&&mode!=5?78:33;
        for(int y=0;y<144;y++)for(int x=0;x<144;x++)Vars.world.tiles.set(x,y,new Tile(x,y,floor,0,0));
        place(68,68,base,team);
        if(mode==6||mode==7||mode==9)place(110,100,base,team);
        for(var item:Vars.content.items())team.core().items.set(item,starting);
        Vars.world.setGenerating(false);
        boolean ok=Build.validPlace(next,team,68,68,0);
        check("permission",in.readBoolean()?1:0,ok?1:0);
        if(ok){
            var builder=UnitTypes.alpha.create(team);
            builder.set(480,480);
            Build.beginPlace(builder,next,team,68,68,0,null);
            granted++;
        }
        var t=Vars.world.tile(68,68);
        var core=(CoreBuild)t.build;
        check("block",in.readShort(),t.block().id);
        check("health",in.readFloat(),core.health);
        check("count",in.readInt(),team.cores().size);
        check("primary",in.readInt(),team.core().pos());
        check("capacity",in.readInt(),core.storageCapacity);
        boolean cut=Build.validBreak(team,68,68);
        check("break",in.readBoolean()?1:0,cut?1:0);
        if(cut)removable++;
        for(var item:Vars.content.items())check("item "+item.name,in.readInt(),team.core().items.get(item));
        cases++;
    }

    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"upgrades.bin"))))){
            while(in.available()>0)row(in);
        }
        if(!failures.isEmpty())throw new AssertionError(failures+" upgrades="+granted+" removable="+removable);
        System.out.println("OK core upgrades build="+Version.buildString()+" cases="+cases+" upgraded="+granted+" removable="+removable);
    }
}
