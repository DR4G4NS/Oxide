import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.world.blocks.power.ConsumeGenerator;

/** Effective fuel filters after block init, including per-item duration overrides. */
public final class ExportFuel {
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# block\titem\tefficiency\tduration\twarmup\texplode_on_full");
        for(var b:Vars.content.blocks())if(b instanceof ConsumeGenerator g){
            System.out.println(b.id+"\t-1\t1.0\t1.0\t"+g.warmupSpeed+"\t"+g.explodeOnFull);
            if(!b.hasItems)continue;
            for(var item:Vars.content.items()){
                if(!b.consumesItem(item))continue;
                float efficiency=g.filterItem==null?1f:g.filterItem.itemEfficiencyMultiplier(item);
                float duration=g.itemDurationMultipliers.get(item,1f);
                System.out.println(b.id+"\t"+item.id+"\t"+efficiency+"\t"+duration+"\t"+g.warmupSpeed+"\t"+g.explodeOnFull);
            }
        }
    }
}
