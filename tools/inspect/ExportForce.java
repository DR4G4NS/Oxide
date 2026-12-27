import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.world.blocks.defense.ForceProjector;
import mindustry.world.consumers.ConsumeItems;

/** Initialized geometry, consumers and recovery rates of building shields. */
public final class ExportForce {
    public static void main(String[] args) {
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\tblock\tsides\trotation\tradius\thealth\tphase_radius\tphase_health\tphase_period\tphase_item\tcooldown\tbroken_cooldown\tcoolant_boost\tcoolant_rate\tcrash_multiplier");
        int n=0;
        for(var block:Vars.content.blocks())if(block instanceof ForceProjector f){
            var stack=((ConsumeItems)f.itemConsumer).items[0];
            if(stack.amount!=1)throw new AssertionError(stack);
            System.out.println(n+++"\t"+f.id+"\t"+f.sides+"\t"+f.shieldRotation+"\t"+f.radius+
                "\t"+f.shieldHealth+"\t"+f.phaseRadiusBoost+"\t"+f.phaseShieldBoost+"\t"+f.phaseUseTime+
                "\t"+stack.item.id+"\t"+f.cooldownNormal+"\t"+f.cooldownBrokenBase+"\t"+f.cooldownLiquid+
                "\t"+f.coolantConsumption+"\t"+f.crashDamageMultiplier);
        }
    }
}
