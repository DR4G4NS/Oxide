import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Blocks;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.distribution.Conveyor.ConveyorBuild;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;

/** Replacing an earlier building can give a program another update.
 * A replacement conveyor can also move its first stack immediately. */
final class CheckLogicEdits {
    static final Map<String,Integer> errors = new LinkedHashMap<>();
    static int scenario, tick, extra, advanced;

    static void compare(int site, String field, float rust, float official) {
        if (Float.compare(rust, official) == 0) return;
        if (errors.merge(field, 1, Integer::sum) <= 5)
            System.err.println("case="+scenario+" tick="+tick+" site="+site+" "+field+" Rust="+rust+" JAR="+official);
    }

    static void run(String editor, String observer, DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Vars.state = new GameState();
        Vars.indexer = new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        for (int i=0; i<3; i++) {
            int site = in.readUnsignedByte();
            var t = Vars.world.tile(10+2*site,10);
            t.setBlock(site==1 ? Blocks.conveyor : Blocks.worldProcessor,Team.sharded,0);
            t.build.placed();
            if (t.build instanceof LogicBuild cpu) cpu.updateCode(site==0 ? editor : observer);
        }
        Vars.world.setGenerating(false);
        for (int i=0; i<3; i++) Vars.world.build(10+2*i,10).updateProximity();
        Time.setInternalTime(0);
        for (tick=0; tick<8; tick++) {
            Time.delta = 1;
            Time.update();
            Groups.build.update();
            for (int site=0; site<3; site++) {
                var b = Vars.world.build(10+2*site,10);
                int slot = b==null ? -1 : Groups.build.rawSeq().indexOf(b,true);
                int calls = b instanceof LogicBuild cpu ? (int)cpu.executor.optionalVar("calls").num() : -1;
                float progress = b instanceof ConveyorBuild belt && belt.len>0 ? belt.ys[0] : -1f;
                compare(site,"block",in.readShort(),b==null ? 0 : b.block.id);
                compare(site,"slot",in.readInt(),slot);
                compare(site,"calls",in.readInt(),calls);
                compare(site,"motion",in.readFloat(),progress);
                if (tick==1) {
                    if (calls>1) extra++;
                    if (progress>0) advanced++;
                }
            }
        }
    }

    static void check(Path dir) throws Exception {
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("logic-edits.bin"))))) {
            var observer = in.readUTF();
            for (int action=0; action<6; action++) {
                var editor = in.readUTF();
                for (int order=0; order<6; order++) {
                    run(editor,observer,in);
                    scenario++;
                }
            }
            if (in.read()!=-1) throw new AssertionError("extra edits");
        }
        System.out.println("World edits cases="+scenario+" updates="+(8*scenario)+" repeated="+extra+" newBelt="+advanced);
        if (!errors.isEmpty()) throw new AssertionError(errors);
    }
}
