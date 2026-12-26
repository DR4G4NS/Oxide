import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.world.Block;
import mindustry.world.blocks.environment.Floor;

/** Item and hardness fields used by Tile.drop, Tile.wallDrop and MinerComp. */
public final class ExportOreDrops {
    public static void main(String[] args) {
        arc.util.Log.logger = (level, text) -> {};
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# block\titem\thardness\twall_ore");
        for (Block block : Vars.content.blocks()) {
            if (block.itemDrop == null) continue;
            System.out.printf("%d\t%d\t%d\t%b%n", block.id, block.itemDrop.id,
                block.itemDrop.hardness, block instanceof Floor f && f.wallOre);
        }
    }
}
