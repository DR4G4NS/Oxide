import arc.Core;
import java.util.StringJoiner;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.type.*;
import mindustry.world.blocks.power.*;
import mindustry.world.blocks.heat.HeatConductor;
import mindustry.world.blocks.production.*;
import mindustry.world.consumers.*;

/** Initialized consumer amounts are per effective tick. Item stacks are per trigger. */
public final class ExportProduction {
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\tname\titems\tliquids\toptional\tproducts\tfluids\tdump_extra\tignore_full\twarmup\tdump_time\tseparation\theat_requirement\toverheat_scale\tmax_efficiency\tsplit");
        for(var b:Vars.content.blocks()){
            if(!(b instanceof mindustry.world.blocks.units.UnitCargoLoader
                || b instanceof Pump || b instanceof GenericCrafter || b instanceof ThermalGenerator
                || b instanceof NuclearReactor || b instanceof ImpactReactor || b instanceof VariableReactor
                || b instanceof Drill || b instanceof BeamDrill || b instanceof WallCrafter
                || b instanceof Separator || b instanceof HeatConductor || b instanceof ConsumeGenerator))continue;
            var items=new StringJoiner(",");
            var liquids=new StringJoiner(",");
            var optional=new StringJoiner(",");
            var products=new StringJoiner(",");
            var outputs=new StringJoiner(",");
            for(var c:b.consumers){
                var src=c.optional?optional:liquids;
                if(c instanceof ConsumeLiquid l)src.add(l.liquid.id+":"+l.amount);
                if(c instanceof ConsumeLiquids ls)for(var l:ls.liquids)src.add(l.liquid.id+":"+l.amount);
                if(c instanceof ConsumeItems is && !c.optional)for(var i:is.items)items.add(i.item.id+":"+i.amount);
            }
            boolean extra=true, ignore=false;
            float warmup=0;
            if(b instanceof GenericCrafter g){
                if(g.outputItems!=null)for(var i:g.outputItems)products.add(i.item.id+":"+i.amount);
                if(g.outputLiquids!=null)for(int j=0;j<g.outputLiquids.length;j++){
                    var l=g.outputLiquids[j];
                    int dir=j<g.liquidOutputDirections.length?g.liquidOutputDirections[j]:-1;
                    outputs.add(l.liquid.id+":"+l.amount+":"+dir);
                }
                extra=g.dumpExtraLiquid;
                ignore=g.ignoreLiquidFullness;
                warmup=g.warmupSpeed;
            }
            float separation=0;
            if(b instanceof Separator s){
                for(var stack:s.results)products.add(stack.item.id+":"+stack.amount);
                separation=s.craftTime;
            }
            if(b instanceof Pump p)warmup=p.warmupSpeed;
            if(b instanceof ThermalGenerator g && g.outputLiquid!=null)
                outputs.add(g.outputLiquid.liquid.id+":"+g.outputLiquid.amount+":-1");
            if(b instanceof ConsumeGenerator g && g.outputLiquid!=null)
                outputs.add(g.outputLiquid.liquid.id+":"+g.outputLiquid.amount+":-1");
            float heat=0,over=0,maximum=1;
            if(b instanceof HeatCrafter h){
                heat=h.heatRequirement;
                over=h.overheatScale;
                maximum=h.maxEfficiency;
            }
            boolean split=b instanceof HeatConductor h && h.splitHeat;
            System.out.println(b.id+"\t"+b.name+"\t"+items+"\t"+liquids+"\t"+optional+"\t"+products+"\t"+outputs+"\t"+extra+"\t"+ignore+"\t"+warmup+"\t"+b.dumpTime+"\t"+separation+"\t"+heat+"\t"+over+"\t"+maximum+"\t"+split);
        }
    }
}
