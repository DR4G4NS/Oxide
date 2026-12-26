import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.world.blocks.defense.*;
import mindustry.world.consumers.ConsumeItems;

/** Projector pulse statistics and the initialized item consumer. */
public final class ExportProjectorStats {
    public static void main(String[] args) {
        arc.util.Log.logger = (level,text) -> {};
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new GameState();
        Vars.content.init();
        int index=0;
        System.out.println("# id block mender reload range strength phase_boost phase_range_boost use_time has_boost item secondary");
        for (var block:Vars.content.blocks()) {
            String fields;
            if (block instanceof MendProjector m)
                fields="true\t"+m.reload+"\t"+m.range+"\t"+m.healPercent+"\t"+m.phaseBoost+
                    "\t"+m.phaseRangeBoost+"\t"+m.useTime+"\ttrue";
            else if (block instanceof OverdriveProjector o)
                fields="false\t"+o.reload+"\t"+o.range+"\t"+o.speedBoost+"\t"+o.speedBoostPhase+
                    "\t"+o.phaseRangeBoost+"\t"+o.useTime+"\t"+o.hasBoost;
            else continue;
            var items=(ConsumeItems)block.findConsumer(c -> c instanceof ConsumeItems);
            if (items.items.length>2) throw new AssertionError("too many items");
            for (var stack : items.items) if(stack.amount!=1) throw new AssertionError("invalid count");
            System.out.println(index+++"\t"+block.id+"\t"+fields+"\t"+items.items[0].item.id+
                "\t"+(items.items.length==2 ? items.items[1].item.id : -1));
        }
    }
}
