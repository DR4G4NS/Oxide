import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.world.blocks.distribution.MassDriver;
import mindustry.world.blocks.payloads.PayloadMassDriver;

public final class ExportDriverStats {
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state=new GameState();
        Vars.content.init();
        int index=0;
        System.out.println("# id block range rotate_speed reload capacity minimum translation bullet_speed bullet_lifetime charge_time knockback max_payload_size payload_speed payload_rotate_speed delay");
        for(var b:Vars.content.blocks()){
            if(b instanceof MassDriver x){
                System.out.println(index+++"\t"+b.id+"\t"+x.range+"\t"+x.rotateSpeed+"\t"+x.reload+"\t"+x.itemCapacity+"\t"+x.minDistribute+"\t"+x.translation+
                    "\t"+x.bulletSpeed+"\t"+x.bulletLifetime+"\t0.0\t"+x.knockback+"\t0.0\t0.0\t0.0\t0.0");
            }
            if(b instanceof PayloadMassDriver x){
                System.out.println(index+++"\t"+b.id+"\t"+x.range+"\t"+x.rotateSpeed+"\t"+x.reload+"\t0\t0\t"+x.length+"\t0.0\t0.0\t"+
                    x.chargeTime+"\t"+x.knockback+"\t"+x.maxPayloadSize+"\t"+x.payloadSpeed+"\t"+x.payloadRotateSpeed+"\t"+x.transferEffect.lifetime);
            }
        }
    }
}
