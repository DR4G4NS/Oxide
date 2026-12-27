import arc.Core;
import java.util.StringJoiner;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.world.blocks.production.*;
import mindustry.world.consumers.ConsumeItems;

/** Read computed per-ore delays after init, including item-specific overrides. */
public final class ExportDrills {
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\tname\tbeam_tier\tbeam_range\tbase_delay\tboost\toutput\tbooster\titem_speed\titem_time\tore_delays");
        for(var b:Vars.content.blocks()){
            int tier=0,range=0,output=-1,booster=-1;
            float delay,boost,itemSpeed=1,itemTime=0;
            var times=new StringJoiner(",");
            if(b instanceof Drill d){
                delay=d.drillTime;
                boost=d.liquidBoostIntensity;
                for(var item:Vars.content.items())times.add(Float.toString(d.getDrillTime(item)));
            }else if(b instanceof BeamDrill d){
                tier=d.tier;
                range=d.range;
                delay=d.drillTime;
                boost=d.optionalBoostIntensity;
                for(var item:Vars.content.items())times.add(Float.toString(d.getDrillTime(item)));
            }else if(b instanceof WallCrafter w){
                delay=w.drillTime;
                boost=w.hasLiquidBooster?w.liquidBoostIntensity:1f;
                output=w.output.id;
                if(w.itemConsumer instanceof ConsumeItems c){
                    booster=c.items[0].item.id;
                    itemSpeed=w.itemBoostIntensity;
                    itemTime=w.boostItemUseTime;
                }
            }else continue;
            var values=new StringJoiner("\t");
            for(var value:new Object[]{b.id,b.name,tier,range,delay,boost,output,booster,itemSpeed,itemTime,times.length()==0?"-":times})values.add(String.valueOf(value));
            System.out.println(values);
        }
    }
}
