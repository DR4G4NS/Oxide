import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.GameState;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.world.Block;
import mindustry.world.Tile;
import mindustry.world.blocks.power.PowerGenerator;
import mindustry.world.blocks.power.PowerGraph;
import mindustry.world.blocks.sandbox.PowerSource;

/** Compare demand and a consumer's hypothetical supply separately. */
public final class CheckPowerDemand {
    static int cases,consumers,blocks;
    static final Map<String,Integer> failures=new TreeMap<>();
    static void same(Block b,int mode,String field,float rust,float jar){
        if(rust==jar)return;
        var label=b.id+" "+b.name+" "+field;
        if(!failures.containsKey(label))System.err.println(label+" mode="+mode+" Rust="+rust+" JAR="+jar);
        failures.merge(label,1,Integer::sum);
    }
    static void sample(DataInputStream in,Block block,int mode)throws Exception{
        Time.delta=in.readFloat();
        int stock=in.readInt();
        float fluid=in.readFloat();
        boolean boost=in.readBoolean(),enabled=in.readBoolean();
        Vars.world.setGenerating(true);
        for(int y=12;y<=28;y++)for(int x=12;x<=28;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var panel=CheckGrid.place(20+block.size/2+1,313);
        var b=CheckGrid.place(20,block.id);
        Vars.world.setGenerating(false);
        b.enabled=enabled;
        if(boost)b.applyBoost(1.75f,4f);
        if(b.items!=null && stock>0)for(var item:Vars.content.items())if(mode<13 || block.itemFilter[item.id])b.items.set(item,stock);
        if(b.liquids!=null && fluid>0)for(var liquid:Vars.content.liquids())if(mode<13 || block.liquidFilter[liquid.id])b.liquids.set(liquid,fluid);
        var graph=new PowerGraph(true);
        graph.add(panel);
        graph.add(b);
        b.power.status=0;
        panel.updateTile();
        b.updateConsumption();
        same(block,mode,"ready",in.readBoolean()?1:0,b.shouldConsumePower?1:0);
        same(block,mode,"demand",in.readFloat(),graph.getPowerNeeded());
        graph.update();
        same(block,mode,"supply",in.readFloat(),b.power.status);
        cases++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Vars.state=new GameState();
        Vars.world.resize(40,40).fill();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"demand.bin"))))){
            for(var b:Vars.content.blocks())if(b.hasPower){
                if(in.readShort()!=b.id)throw new AssertionError("grid identity at "+b.name);
                blocks++;
                var spec=b.consPower;
                same(b,-1,"usage",in.readFloat(),spec==null?0:spec.usage);
                same(b,-1,"output",in.readFloat(),b instanceof PowerSource s?s.powerProduction:
                    b instanceof PowerGenerator g?g.powerProduction:0);
                same(b,-1,"capacity",in.readFloat(),spec==null?0:spec.capacity);
                if(spec==null || spec.buffered)continue;
                consumers++;
                for(int mode=0;mode<16;mode++)sample(in,b,mode);
            }
            if(in.read()!=-1)throw new AssertionError("trailing demand data");
        }
        if(!failures.isEmpty())throw new AssertionError(failures);
        System.out.printf("OK demand build=%s blocks=%d consumers=%d cases=%d%n",Version.buildString(),blocks,consumers,cases);
    }
}
