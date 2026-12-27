import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.power.PowerGraph;

/** Distinguish a request, coverage and an unavailable consumer's estimate.
 * Compare the graph's post-distribution battery balance in actual energy. */
public final class CheckDrillPower {
    static int cases,errors;
    static String label;
    static void same(String field,float rust,float jar,float tolerance){
        if(!Float.isFinite(rust)||!Float.isFinite(jar)||Math.abs(rust-jar)>tolerance){
            if(++errors<=20)System.err.println(label+" "+field+" Rust="+rust+" JAR="+jar);
        }
    }
    static void test(DataInputStream in)throws Exception{
        Groups.clear();
        Vars.world.resize(32,32).fill();
        var block=Vars.content.block(in.readShort());
        int mode=in.readUnsignedByte();
        float scale=in.readFloat();
        Time.delta=in.readFloat();
        boolean solar=in.readBoolean();
        int cell=in.readUnsignedByte();
        label=block+" mode="+mode+" solar="+solar+" battery="+cell+" scale="+scale+" dt="+Time.delta;
        Team.sharded.rules().cheat=mode==4;
        for(int x=13;x<20;x++)for(int y=13;y<20;y++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,mode!=1?167:0,0));
        Vars.world.tile(16,16).setBlock(block,Team.sharded);
        var b=Vars.world.build(16,16);
        b.updateProximity();
        b.enabled=mode!=3;
        if(mode==2)b.items.add(Items.copper,block.itemCapacity);
        if(scale!=1f)b.applyBoost(scale,50f);
        var graph=new PowerGraph(true);
        graph.add(b);
        if(solar){
            var tile=Vars.world.tile(15-(block.size-1)/2,16);
            tile.setBlock(Blocks.solarPanel,Team.sharded);
            tile.build.updateTile();
            graph.add(tile.build);
        }
        Building battery=null;
        if(cell!=0){
            var tile=Vars.world.tile(17+block.size/2,16);
            tile.setBlock(Blocks.battery,Team.sharded);
            battery=tile.build;
            battery.power.status=cell==2?1375f/4000f:0f;
            graph.add(battery);
        }
        b.updateConsumption();
        same("demand",in.readFloat(),graph.getPowerNeeded(),0f);
        graph.update();
        same("supply",in.readFloat(),b.power.status,0.000001f);
        same("stored",in.readFloat(),battery==null?-1f:battery.power.status*4000f,0.00025f);
        cases++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"drill-power.bin"))))){
            for(int i=0;i<240;i++)test(in);
            if(in.read()!=-1)throw new IOException("trailing graph data");
        }
        if(errors>0)throw new AssertionError(errors+" power differences");
        System.out.println("OK drill power build="+Version.buildString()+" graphs="+cases);
    }
}
