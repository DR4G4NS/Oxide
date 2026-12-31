import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.SectorInfo;
import mindustry.gen.Building;
import mindustry.world.blocks.sandbox.ItemSource.ItemSourceBuild;
import mindustry.world.blocks.sandbox.LiquidSource.LiquidSourceBuild;

/** Test selection changes, modifiers, blocked dumps and campaign production
 * with real source and void builds on both editions. */
public final class CheckSources {
    static final Map<String,Integer> diffs=new LinkedHashMap<>();
    static int layout,tick,samples;
    static void failure(String key,String detail){
        if(diffs.merge(key,1,Integer::sum)==1)
            System.err.println("layout="+layout+" tick="+tick+" "+detail);
    }
    static void check(String name,float rust,float official){
        if(rust!=official)failure(name,name+" Rust="+rust+" JAR="+official);
    }
    public static void main(String[] args)throws Exception {
        Path path=Path.of(args[0]);
        CheckRoundState.init(path);
        var deltas=SectorInfo.class.getDeclaredField("productionDeltas");
        deltas.setAccessible(true);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(path.resolve("sources.bin"))))){
            for(layout=0;layout<3;layout++){
                CheckShipping.init();
                var info=CheckShipping.live.info;
                var items=(ItemSourceBuild)CheckPads.place(10<<16|8,412);
                var fluids=(LiquidSourceBuild)CheckPads.place(10<<16|16,414);
                var sinks=new ArrayList<Building>();
                if(layout!=0){
                    sinks.add(CheckPads.place(11<<16|8,413));
                    sinks.add(CheckPads.place(11<<16|16,415));
                }
                for(tick=1;tick<=720;tick++){
                    Time.delta=in.readFloat();
                    info.update();
                    Time.time+=Time.delta;
                    Time.setInternalTime(Time.time);
                    int selected=tick<=222?0:tick<=451?1:tick<500?-1:0;
                    items.outputItem=selected<0?null:Vars.content.item(selected);
                    fluids.source=selected<0?null:Vars.content.liquid(selected);
                    for(var sink:sinks)sink.enabled=layout==1 || tick<310 || tick>=560;
                    for(var build:List.<Building>of(items,fluids)){
                        build.enabled=tick<80 || tick>=140;
                        if(tick==163)build.applyBoost(1.75f,35);
                        if(tick==520)build.applySlowdown(0.375f,44);
                        build.update();
                        try {CheckDucts.check(in,build,tick);}
                        catch(AssertionError err){failure(build.block.name,err.getMessage());}
                        samples++;
                    }
                    check("counter",in.readFloat(),items.counter);
                    int[] made=(int[])deltas.get(info);
                    for(int i=0;i<2;i++){
                        check("made",in.readInt(),made==null?0:made[i]);
                        var stat=info.rawProduction.get(Vars.content.item(i));
                        check("mean",in.readFloat(),stat==null?0:stat.mean);
                    }
                }
            }
            if(in.read()!=-1 || !diffs.isEmpty())throw new AssertionError("sources "+diffs);
        }
        System.out.println("OK sources build="+Version.buildString()+" layouts=3 ticks=2160 bodies="+samples+" snapshots="+samples/120);
    }
}
