import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.world.blocks.defense.RegenProjector;
import mindustry.world.consumers.ConsumeLiquid;
import mindustry.world.consumers.ConsumeItems;

/** Defense parameters and consumption from the initialized vanilla block. */
public final class ExportRegen {
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\tblock\tside\tpercent\tmultiplier\tperiod\tchance\tpower\tcapacity\tliquid\trate\titem\tamount");
        int n=0;
        for(var b:Vars.content.blocks())if(b instanceof RegenProjector s){
            var hydrogen=(ConsumeLiquid)s.findConsumer(c->c instanceof ConsumeLiquid);
            var phase=(ConsumeItems)s.findConsumer(c->c instanceof ConsumeItems);
            if(phase.items.length!=1||!phase.optional||s.noUpdateDisabled)throw new AssertionError(s.name);
            var stack=phase.items[0];
            System.out.println(n+++"\t"+s.id+"\t"+s.range*(float)Vars.tilesize+"\t"+s.healPercent+
                "\t"+s.optionalMultiplier+"\t"+s.optionalUseTime+"\t"+s.effectChance+"\t"+s.consPower.usage+
                "\t"+s.liquidCapacity+"\t"+hydrogen.liquid.id+"\t"+hydrogen.amount+"\t"+stack.item.id+"\t"+stack.amount);
        }
        if(n!=1)throw new AssertionError("unexpected number of regen projectors");
    }
}
