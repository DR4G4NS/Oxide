import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.world.blocks.campaign.LandingPad;
import mindustry.world.blocks.campaign.LaunchPad;
import mindustry.world.consumers.ConsumeLiquid;

public final class ExportPadStats {
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state=new GameState();
        Vars.content.init();
        int index=0;
        System.out.println("# id block duration cooldown mixed liquid amount");
        for(var b:Vars.content.blocks()){
            if(b instanceof LaunchPad x){
                int liquid=-1;
                float rate=0f;
                for(var c:b.consumers)if(c instanceof ConsumeLiquid l){
                    liquid=l.liquid.id;
                    rate=l.amount;
                }
                System.out.println(index+++"\t"+b.id+"\t"+x.launchTime+"\t0.0\t"+x.acceptMultipleItems+"\t"+liquid+"\t"+rate);
            }
            if(b instanceof LandingPad x){
                System.out.println(index+++"\t"+b.id+"\t"+x.arrivalDuration+"\t"+x.cooldownTime+"\tfalse\t"+x.consumeLiquid.id+"\t"+x.consumeLiquidAmount);
            }
        }
    }
}
