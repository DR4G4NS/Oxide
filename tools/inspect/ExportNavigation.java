import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.world.blocks.environment.Floor;
import mindustry.world.blocks.environment.OverlayFloor;

/** Terrain, tile data and block placement properties shared with the server. */
public final class ExportNavigation {
    public static void main(String[] args) {
        arc.util.Log.logger = (level, text) -> {};
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id solid team_passable floor deep damages liquid overlay placeable_floor save_data forced_team");
        for (var block : Vars.content.blocks()) {
            var floor = block instanceof Floor f ? f : null;
            System.out.printf("%d\t%b\t%b\t%b\t%b\t%b\t%b\t%b\t%b\t%b\t%d%n", block.id, block.solid,
                block.teamPassable, floor != null, floor != null && floor.isDeep(),
                floor != null && floor.damages(), floor != null && floor.isLiquid,
                block instanceof OverlayFloor, floor != null && !floor.isOverlay() && !floor.isAir(),
                block.saveData, block.forceTeam == null ? -1 : block.forceTeam.id);
        }
    }
}
