import arc.Core;
import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.blocks.campaign.LandingPad.LandingPadBuild;
import mindustry.world.blocks.campaign.LaunchPad.LaunchPadBuild;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;

/** Order in one building group, including random draws made on a headless descent. */
public final class CheckPadTurns {
    static final Map<String, Integer> errors = new LinkedHashMap<>();
    static int trial, tick, occupied, observed, launches, cooled, frames;
    static void compare(String field, long rust, long actual) {
        if (rust != actual && errors.merge(field, 1, Integer::sum) <= 2)
            System.err.println("trial="+trial+" tick="+tick+" "+field+" Rust="+rust+" JAR="+actual);
    }

    static void value(DataInputStream in, String field, double actual) throws IOException {
        compare(field, in.readInt(), Float.floatToRawIntBits((float)actual));
    }

    static void replay(String code, DataInputStream in) throws IOException {
        Groups.clear();
        Time.clear();
        Vars.state = new GameState();
        Vars.state.rules.allowEditWorldProcessors=true;
        Vars.indexer = new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32, 32).fill();
        int[] blocks = {in.readShort(), 428, 443};
        int[] positions = {9 << 16 | 10, 19 << 16 | 10, 14 << 16 | 18};
        var sites = new Building[3];
        for (int i=0; i<3; i++) {
            int j = in.readUnsignedByte();
            var tile = Vars.world.tile(positions[j]);
            tile.setBlock(Vars.content.block(blocks[j]), Team.sharded, 0);
            sites[j] = tile.build;
            tile.build.placed();
        }
        Vars.world.setGenerating(false);
        for (var b : sites) b.updateProximity();
        var pod = (LaunchPadBuild)sites[0];
        var dock = (LandingPadBuild)sites[1];
        var logic = (LogicBuild)sites[2];
        dock.config = Items.copper;
        logic.updateCode(code);
        if (logic.executor.instructions.length!=8) throw new AssertionError("processor");
        Time.setInternalTime(0);
        for (tick=0; tick<320; tick++) {
            Time.delta = in.readFloat();
            Time.update();
            Vars.state.updateId++;
            pod.power.status = 1;
            if (tick%80==1) {
                pod.launchCounter = blocks[0]==426 ? 1199 : 1799;
                if (blocks[0]==427) pod.liquids.set(Liquids.oil, 40);
            }
            if (tick==0 || tick==177) {
                dock.items.clear();
                dock.liquids.set(Liquids.water, 1500);
            }
            if (dock.arriving!=null) cooled++;
            int old = Groups.all.size();
            Mathf.rand.setSeed(9123+tick);
            Groups.build.update();
            compare("random", in.readLong(), Mathf.rand.nextLong());
            launches += Groups.all.size()-old;
            for (var name : new String[]{"cargo", "charged", "landed", "level"}) {
                double reading = logic.executor.optionalVar(name).num();
                value(in, name, reading);
                if (name.equals("landed") && reading>0) observed++;
            }
            compare("launch stock", in.readInt(), pod.items.total());
            compare("landing stock", in.readInt(), dock.items.total());
            value(in, "charge", pod.sense(LAccess.progress));
            value(in, "water", dock.liquids.get(Liquids.water));
            if (dock.items.any()) occupied++;
            frames++;
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Core.files = new arc.mock.MockFiles();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0], "pad-turns.bin"))))) {
            String code = in.readUTF();
            for (trial=0; trial<16; trial++) replay(code, in);
            if (in.read()!=-1) throw new AssertionError("extra transit data");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK pad turns build="+Version.buildString()+" cases="+trial+" frames="+frames+
            " launches="+launches+" cooling="+cooled+" occupied="+occupied+" observed="+observed);
    }
}
