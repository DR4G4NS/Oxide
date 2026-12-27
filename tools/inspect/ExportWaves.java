import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.game.Waves;

/** Stock spawn groups selected by Map.rules when the map supplies none. */
public final class ExportWaves {
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# unit\tbegin\tend\tspacing\tmax\tscaling\tshields\tshield_scaling\tamount\teffect\titem\titem_amount");
        for(var g:new Waves().get()){
            if(g.spawn!=-1||g.team!=null||g.payloads!=null)throw new AssertionError("extended group "+g);
            System.out.println(g.type.id+"\t"+g.begin+"\t"+g.end+"\t"+g.spacing+"\t"+g.max+
                "\t"+g.unitScaling+"\t"+g.shields+"\t"+g.shieldScaling+"\t"+g.unitAmount+
                "\t"+(g.effect==null?-1:g.effect.id)+"\t"+(g.items==null?-1:g.items.item.id)+
                "\t"+(g.items==null?0:g.items.amount));
        }
    }
}
