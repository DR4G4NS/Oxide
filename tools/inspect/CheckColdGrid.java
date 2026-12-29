import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.gen.*;
import mindustry.world.Block;

/** First graph samples on placement, disable and re-enable, without a prior manual consumption pass. */
public final class CheckColdGrid {
    static final Map<String,Integer> errors = new LinkedHashMap<>();
    static int blocks, tick, active, served, measured;
    static Block type;
    static void equal(String field,float rust,float actual) {
        if (Float.compare(rust,actual)==0) return;
        String key=type.name+"."+field;
        if (errors.merge(key,1,Integer::sum)<=1)
            System.err.println(key+" tick="+tick+" Rust="+rust+" JAR="+actual);
    }

    static void circuit(DataInputStream in) throws IOException {
        Groups.clear();
        Time.clear();
        Vars.state = new GameState();
        Vars.indexer = new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(40,40).fill();
        var panel = CheckGrid.place(17,313);
        var bank = CheckGrid.place(18,306);
        var machine = CheckGrid.place(19+(type.size-1)/2,type.id);
        Vars.world.setGenerating(false);
        for (var b:new Building[]{panel,bank,machine}) b.updateProximity();
        if (bank.power.graph!=panel.power.graph || machine.power.graph!=bank.power.graph)
            throw new AssertionError("disconnected consumer "+type.name);
        bank.power.status = 0.5f;
        Time.time = 0;
        Time.setInternalTime(0);
        for (tick=0; tick<8; tick++) {
            Time.delta = 1;
            Time.update();
            Vars.state.updateId++;
            machine.enabled = tick<3 || tick>=5;
            Groups.powerGraph.update();
            Groups.build.update();
            equal("admission",in.readBoolean()?1:0,machine.shouldConsumePower?1:0);
            equal("supply",in.readFloat(),machine.power.status);
            equal("cell",in.readFloat(),bank.power.status);
            equal("demand",in.readFloat(),bank.power.graph.getLastScaledPowerOut()*60f);
            if (machine.shouldConsumePower) active++;
            if (machine.power.status>0) served++;
            if (bank.power.graph.getLastScaledPowerOut()>0) measured++;
        }
        blocks++;
    }

    public static void main(String[] args)throws Exception {
        Version.init();
        CheckLogicControl.init();
        Vars.collisions = new mindustry.entities.EntityCollisions();
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"cold-grid.bin"))))) {
            for (var b : Vars.content.blocks()) {
                if (b.consPower==null || b.consPower.buffered) continue;
                type=b;
                if (in.readShort()!=b.id) throw new AssertionError("unrecognized power consumer "+b.name);
                try { circuit(in); } catch (Throwable problem) { throw new AssertionError(b.name,problem); }
            }
            if (in.read()!=-1) throw new AssertionError("trailing power data");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK cold grid build="+Version.buildString()+" blocks="+blocks+" steps="+blocks*8
            +" active="+active+" served="+served+" measured="+measured);
    }
}
