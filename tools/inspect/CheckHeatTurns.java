import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;

/** World processor observations and live heat after complete building updates. */
public final class CheckHeatTurns {
    static final Map<String, Integer> errors = new LinkedHashMap<>();
    static final String[] names = {"input", "first", "second", "divided", "received", "changes"};
    static int layout, tick, sampled, hot, off, frames;
    static void equal(String field, float rust, float jar) {
        if (Float.compare(rust, jar) != 0 && errors.merge(field, 1, Integer::sum) <= 3)
            System.err.println("layout=" + layout + " step=" + tick + " " + field + " Rust=" + rust + " JAR=" + jar);
    }
    static void run(String code, DataInputStream in) throws IOException {
        Groups.clear();
        Time.clear();
        Vars.state = new GameState();
        Vars.indexer = new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32, 32).fill();
        var sites = new Building[6];
        for (int i = 0; i < sites.length; i++) {
            int index = in.readUnsignedByte();
            var block = Vars.content.block(in.readShort());
            var tile = Vars.world.tile(in.readInt(), in.readInt());
            tile.setBlock(block, Team.sharded, 0);
            sites[index] = tile.build;
            tile.build.placed();
        }
        Vars.world.setGenerating(false);
        for (var b : sites) b.updateProximity();
        var cpu = (LogicBuild) sites[5];
        cpu.updateCode(code);
        if (cpu.executor.instructions.length != 15) throw new AssertionError("program size");
        Time.setInternalTime(0);
        for (tick=0; tick<192; tick++) {
            Time.delta = in.readFloat();
            Time.update();
            Vars.state.updateId++;
            sites[2].enabled = in.readBoolean();
            Groups.build.update();
            frames++;
            for (String name : names) {
                float actual = (float)cpu.executor.optionalVar(name).num();
                equal(name, in.readFloat(), actual);
                if (actual > 0 && !name.equals("changes")) sampled++;
            }
            equal("enabled", in.readUnsignedByte(), sites[0].enabled ? 1 : 0);
            if (!sites[0].enabled) off++;
            for (int ix=0; ix<5; ix++) {
                float actual = (float)sites[ix].sense(LAccess.heat);
                equal("heat-" + ix, in.readFloat(), actual);
                if (actual>0) hot++;
            }
        }
    }
    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        Core.files = new arc.mock.MockFiles();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"heat-turns.bin"))))) {
            String code = in.readUTF();
            for (layout=0; layout<24; layout++) run(code, in);
            if (in.read()!=-1) throw new AssertionError("extra heat data");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK heat turns build=" + Version.buildString() + " layouts=" + layout +
            " frames=" + frames + " sampled=" + sampled + " hot=" + hot + " off=" + off);
    }
}
