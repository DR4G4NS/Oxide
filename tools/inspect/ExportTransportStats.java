import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.world.blocks.distribution.*;
import mindustry.world.blocks.storage.Unloader;

/** Raw transport values after all blocks and their defaults have initialized. */
public final class ExportTransportStats {
    public static void main(String[] args) {
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state=new GameState();
        Vars.content.init();
        int index=0;
        System.out.println("# id block rotate speed capacity buffer range transport_time base_efficiency recharge output_router push_units");
        for (var b:Vars.content.blocks()) {
            float speed=0, base=0, recharge=0, transport=0;
            int range=0,buffer=0;
            boolean pushes=false, router=false;
            if (b instanceof ItemBridge x) {
                range=x.range;
                transport=x.transportTime;
                if (x instanceof BufferedItemBridge y) {
                    speed=y.speed;
                    buffer=y.bufferCapacity;
                }
            } else if (b instanceof DirectionBridge x) {
                range=x.range;
                if(x instanceof DuctBridge y)speed=y.speed;
            } else if (b instanceof Conveyor x) {
                speed=x.speed;
                pushes=x.pushUnits;
            } else if (b instanceof StackConveyor x) {
                speed=x.speed;
                recharge=x.recharge;
                router=x.outputRouter;
                base=x.baseEfficiency;
            } else if (b instanceof Junction x) {
                speed=x.speed;
                buffer=x.capacity;
            } else if (b instanceof Router x) speed=x.speed;
            else if (b instanceof Duct x) speed=x.speed;
            else if (b instanceof DuctRouter x) {
                speed=x.speed;
                if(x instanceof StackRouter y)base=y.baseEfficiency;
            } else if (b instanceof OverflowDuct x) speed=x.speed;
            else if (b instanceof DirectionalUnloader x) speed=x.speed;
            else if (b instanceof Unloader x) speed=x.speed;
            else if (!(b instanceof Sorter || b instanceof OverflowGate || b instanceof MassDriver)) continue;
            System.out.println(index+++"\t"+b.id+"\t"+b.rotate+"\t"+speed+"\t"+b.itemCapacity+"\t"+buffer+"\t"+range+
                "\t"+transport+"\t"+base+"\t"+recharge+"\t"+router+"\t"+pushes);
        }
    }
}
