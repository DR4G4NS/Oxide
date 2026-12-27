import arc.Core;
import java.util.Locale;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.world.blocks.logic.*;

/** Report initialized processor budgets, memory and I/O dimensions without client rendering. */
public final class ExportLogicStats {
    public static void main(String[] args) {
        arc.util.Log.logger = (level, text) -> {};
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new GameState();
        Vars.content.init();
        for (var block : Vars.content.blocks()) {
            String data;
            if (block instanceof LogicBlock p) {
                data = String.format(Locale.ROOT, "processor\t%d\t%d\t%d\t%s", p.instructionsPerTick,
                    p.privileged ? p.maxInstructionsPerTick : p.instructionsPerTick, p.maxInstructionScale, p.range);
            } else if (block instanceof MemoryBlock mem) {
                data = "memory\t"+mem.memoryCapacity;
            } else if (block instanceof CanvasBlock c) {
                data = "canvas\t"+c.canvasSize+"\t"+c.palette.length+"\t"+c.bitsPerPixel;
            } else if (block instanceof MessageBlock m) {
                data = "message\t"+m.maxTextLength+"\t"+m.maxNewlines;
            } else if (block instanceof LogicDisplay d) {
                data = "display\t"+d.displaySize+"\t"+(d instanceof TileableLogicDisplay t ? t.frameSize : 0);
            } else if (block instanceof SwitchBlock) {
                data = "switch";
            } else continue;
            System.out.println(block.id+"\t"+block.name+"\t"+data);
        }
    }
}
