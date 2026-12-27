import arc.Core;
import java.util.StringJoiner;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.type.*;
import mindustry.world.blocks.power.*;
import mindustry.world.blocks.heat.HeatConductor;
import mindustry.world.blocks.production.*;
import mindustry.world.consumers.*;

/** Thermal and destruction values after block initialization. */
public final class ExportReactor {
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# block\tname\tduration\twarmup\tcooling\theating\theat_output\theat_speed\theat_cost\tambient_time\theat_required\tinstability\tmin_warmup\tradius\tdamage\tignition\tignition_scale\tpropagation\tbreak_props\tballs\tpuddle\tpuddles\tpuddle_range\tpuddle_amount");
        for(var b:Vars.content.blocks()){
            if(!(b instanceof PowerGenerator g))continue;
            float duration=0,warmup=0,cooling=0,heating=0,output=0,speed=0,cost=0,ambient=0,heat=0,unstable=0;
            if(g instanceof NuclearReactor n){
                duration=n.itemDuration;
                heating=n.heating;
                output=n.heatOutput;
                speed=n.heatWarmupRate;
                cost=n.heatConsumeRate;
                cooling=n.coolantPower;
                ambient=n.ambientCooldownTime;
            }else if(g instanceof ImpactReactor i){
                duration=i.itemDuration;
                warmup=i.warmupSpeed;
            }else if(g instanceof VariableReactor v){
                warmup=v.warmupSpeed;
                heat=v.maxHeat;
                unstable=v.unstableSpeed;
            }else if(g instanceof HeaterGenerator h){
                duration=h.itemDuration;
                warmup=h.warmupSpeed;
                output=h.heatOutput;
                speed=h.warmupRate;
            }else continue;
            var values=new StringJoiner("\t");
            for(var v:new Object[]{g.id,g.name,duration,warmup,cooling,heating,output,speed,cost,ambient,heat,unstable,g.explosionMinWarmup,g.explosionRadius,g.explosionDamage,g.explosionIgnitionChance,g.explosionScaleIgnitionChance,g.explosionSpeed,g.explosionBreaksProps,g.explosionFireballs,g.explosionPuddleLiquid==null?-1:g.explosionPuddleLiquid.id,g.explosionPuddles,g.explosionPuddleRange,g.explosionPuddleAmount}){
                values.add(String.valueOf(v));
            }
            System.out.println(values);
        }
    }
}
