import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.world.blocks.defense.ShockwaveTower;
import mindustry.world.consumers.ConsumeLiquids;

/** Defense parameters and consumption from the initialized vanilla block. */
public final class ExportShockwave {
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\tblock\trange\treload\tdamage\tfalloff\tinterval\tcooldown\tpower\tcapacity\tliquid\trate");
        int n=0;
        for(var b:Vars.content.blocks())if(b instanceof ShockwaveTower s){
            var consumer=(ConsumeLiquids)s.findConsumer(c->c instanceof ConsumeLiquids);
            if(consumer.liquids.length!=1)throw new AssertionError(s.name);
            var stack=consumer.liquids[0];
            System.out.println(n+++"\t"+s.id+"\t"+s.range+"\t"+s.reload+"\t"+s.bulletDamage+
                "\t"+s.falloffCount+"\t"+s.checkInterval+"\t"+s.cooldownMultiplier+"\t"+s.consPower.usage+
                "\t"+s.liquidCapacity+"\t"+stack.liquid.id+"\t"+stack.amount);
        }
        if(n!=1)throw new AssertionError("unexpected number of shockwave towers");
    }
}
