import arc.Core;
import java.util.Locale;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.world.meta.BlockFlag;

/** Construction flags and storage defaults after block initialization. */
public final class ExportBlockStats {
    public static void main(String[] args) {
        arc.util.Log.logger = (level, text) -> {};
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\tflags\titems\tliquids\talways_allow_deposit");
        for (var block : Vars.content.blocks()) {
            int flags = 0;
            for (var flag : BlockFlag.all) if (block.flags.contains(flag)) flags |= 1 << flag.ordinal();
            System.out.printf(Locale.ROOT, "%d\t%d\t%d\t%s\t%b%n", block.id, flags,
                block.hasItems ? block.itemCapacity : 0,
                block.hasLiquids ? block.liquidCapacity : 0f, block.alwaysAllowDeposit);
        }
    }
}
