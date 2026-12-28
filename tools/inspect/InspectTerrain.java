import arc.util.noise.VectorTable;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.world.blocks.environment.OreBlock;

/** Export numeric terrain metadata used for filter defaults and interpolation. */
public final class InspectTerrain {
    public static void main(String[] args) throws ReflectiveOperationException {
        if (args.length == 1 && args[0].equals("gradients")) {
            var field = VectorTable.class.getDeclaredField("randomVectors");
            field.setAccessible(true);
            double[] values = (double[])field.get(null);
            System.out.println("# gradient x y z");
            for (int i = 0; i + 2 < values.length; i += 3)
                System.out.printf("%s\t%s\t%s%n", values[i], values[i + 1], values[i + 2]);
            return;
        }
        mindustry.graphics.CacheLayer.init();
        Vars.headless = true;
        arc.Core.settings = new arc.Settings();
        Vars.state = new mindustry.core.GameState();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id floor overlay ore surface needsSurface deep solid decoration defaultOre threshold scale");
        for (var block : Vars.content.blocks()) {
            var f = block.isFloor() ? block.asFloor() : null;
            System.out.printf("%d\t%b\t%b\t%b\t%b\t%b\t%b\t%b\t%d\t%b\t%s\t%s%n",
                block.id, f != null, block.isOverlay(), f instanceof OreBlock,
                f != null && f.hasSurface(), f != null && f.needsSurface,
                f != null && f.isDeep(), block.solid, f != null && block.inEditor ? f.decoration.id : 0,
                block.isOverlay() && block.asFloor().oreDefault,
                f == null ? 0f : f.oreThreshold, f == null ? 0f : f.oreScale);
        }
    }
}
