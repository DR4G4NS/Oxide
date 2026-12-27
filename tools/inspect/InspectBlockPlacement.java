import arc.Core;
import java.util.*;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.world.Block;
import mindustry.world.blocks.distribution.*;
import mindustry.world.blocks.environment.*;
import mindustry.world.blocks.storage.CoreBlock;

/** Export the initialized replacement groups, including shared base types. */
public final class InspectBlockPlacement {
    static String kind(Block block){
        if(block instanceof CoreBlock)return "core";
        if(block instanceof StackConveyor)return "stack";
        if(block instanceof Conveyor)return "belt";
        if(block instanceof RemoveOre)return "clearOre";
        if(block instanceof RemoveWall)return "clearWall";
        if(block instanceof StaticWall)return "wall";
        return "ordinary";
    }

    public static void main(String[] args) {
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state=new mindustry.core.GameState();
        Vars.content.init();
        Map<Class<?>,Integer> family = new HashMap<>();
        System.out.println("# ID size group replaceable alwaysReplace rotate quickRotate privileged anyReplace subclass kind synthetic allowRepair instantBuild breakable overlap canPickUp canCreatePayload");
        for (Block block : Vars.content.blocks()) {
            for (int r = 0; r < 4; r++) {
                if (block.planRotation(r) != (block.rotate ? r : 0))
                    throw new AssertionError("unexpected plan rotation for " + block.name);
            }
            int id=block.subclass==null?-1:family.computeIfAbsent(block.subclass, key->(int)block.id);
            boolean pickup=block.hasBuilding() && block.newBuilding().create(block,mindustry.game.Team.sharded).canPickup();
            System.out.printf(Locale.ROOT,"%d\t%d\t%s\t%b\t%b\t%b\t%b\t%b\t%b\t%d\t%s\t%b\t%b\t%b\t%b\t%s\t%b\t%b%n",
                block.id, block.size, block.group.name(), block.replaceable,
                block.alwaysReplace, block.rotate, block.quickRotate, block.privileged,
                block.group.anyReplace,id,kind(block),block.synthetic(),block.allowDerelictRepair,
                block.instantBuild,block.destructible||block.breakable||block.update,block.placeOverlapRange,
                pickup && block.buildVisibility!=mindustry.world.meta.BuildVisibility.hidden,
                pickup && block.synthetic());
        }
    }
}
