import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.world.blocks.units.RepairTower;
import mindustry.world.blocks.units.RepairTurret;
import mindustry.world.consumers.ConsumeLiquid;

/** Export the parameters used by the two repair beams and the ozone tower. */
public final class ExportRepairStats {
    public static void main(String[] args)throws Exception{
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        var timer=RepairTower.class.getDeclaredField("refreshInterval");
        timer.setAccessible(true);
        System.out.println("# id\tblock\tradius\theal\tpower\tcapacity\tliquid\trate\tcoolant\trefresh\tperiod");
        int i=0;
        for(var b:Vars.content.blocks()){
            if(b instanceof RepairTurret s){
                System.out.println(i+++"\t"+s.id+"\t"+s.repairRadius+"\t"+s.repairSpeed+
                    "\t"+s.powerUse+"\t"+(s.hasLiquids?s.liquidCapacity:0f)+"\t-1\t"+
                    (s.acceptCoolant?s.coolantUse:0f)+"\t"+(s.acceptCoolant?s.coolantMultiplier:0f)+"\t20.0\t0.0");
            }else if(b instanceof RepairTower s){
                var gas=(ConsumeLiquid)s.findConsumer(c->c instanceof ConsumeLiquid);
                System.out.println(i+++"\t"+s.id+"\t"+s.range+"\t"+s.healAmount+
                    "\t"+s.consPower.usage+"\t"+s.liquidCapacity+"\t"+gas.liquid.id+"\t"+gas.amount+
                    "\t0.0\t"+timer.getFloat(null)+"\t"+s.circleSpeed);
            }
        }
        if(i!=3)throw new AssertionError("unexpected repair station count");
    }
}
