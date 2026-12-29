import arc.Core;
import arc.math.geom.QuadTree;
import arc.math.geom.Rect;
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
import mindustry.world.blocks.defense.MendProjector;
import mindustry.world.blocks.defense.OverdriveProjector;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;
import mindustry.world.consumers.ConsumeItems;

/** Observe real building callbacks and the processor on either side of a pulse. */
public final class CheckProjectorTurns {
    static final Map<String, Integer> errors = new LinkedHashMap<>();
    static int trial, tick, sleeping, paused, accelerated, repaired, frames, gaps;
    static void check(String field, float rust, float actual) {
        if (Float.floatToIntBits(rust)!=Float.floatToIntBits(actual) && errors.merge(field,1,Integer::sum)<=2)
            System.err.println("trial="+trial+" tick="+tick+" "+field+" Rust="+rust+" JAR="+actual);
    }

    static void replay(String code, DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Vars.state = new GameState();
        Vars.indexer = new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        int[] blocks = {in.readShort(),349,257,443};
        int[] positions = {11 << 16 | 15, 15 << 16 | 15, 11 << 16 | 11, 15 << 16 | 11};
        var sites = new Building[4];
        for (int i=0; i<4; i++) {
            int j = in.readUnsignedByte();
            var tile = Vars.world.tile(positions[j]);
            tile.setBlock(Vars.content.block(blocks[j]),Team.sharded,0);
            sites[j] = tile.build;
            tile.build.placed();
        }
        Vars.world.setGenerating(false);
        for (var b : sites) b.updateProximity();
        Team.sharded.data().buildingTree = new QuadTree<>(new Rect(0,0,256,256));
        for (var b : sites) Team.sharded.data().buildingTree.insert(b);
        var source = sites[0];
        var req = (ConsumeItems)source.block.findConsumer(c -> c instanceof ConsumeItems);
        for (var stack : req.items) source.items.add(stack.item,3);
        if (source instanceof MendProjector.MendBuild m) m.charge=0;
        if (source instanceof OverdriveProjector.OverdriveBuild o) o.charge=0;
        sites[1].health=70;
        sites[2].health=25;
        var logic=(LogicBuild)sites[3];
        logic.updateCode(code);
        if (logic.executor.instructions.length!=8) throw new AssertionError("processor");
        var duration=Building.class.getDeclaredField("timeScaleDuration");
        duration.setAccessible(true);
        Time.setInternalTime(0);
        int durationTicks=in.readShort();
        if (durationTicks!=(blocks[0]==247?300:240)) throw new AssertionError("frame count");
        for (tick=0; tick<durationTicks; tick++) {
            Time.delta=in.readFloat();
            Time.update();
            Vars.state.updateId++;
            source.power.status=tick<80?0:1;
            source.enabled=tick<108 || tick>=116;
            if (tick==80 || tick==151 || tick==240) {
                if (source instanceof MendProjector.MendBuild m) {
                    m.charge=((MendProjector)m.block).reload-0.25f;
                    m.heat=1;
                }
                if (source instanceof OverdriveProjector.OverdriveBuild o) {
                    o.charge=((OverdriveProjector)o.block).reload-0.25f;
                    o.heat=1;
                }
            }
            if (tick==115) sites[2].noSleep();
            if (tick==4 || tick==167) sites[1].applySlowdown(0.5f,5.25f);
            Groups.build.update();
            for (var name : new String[]{"gunhp","belthp","gunspeed","beltspeed","turns"})
                check(name,in.readFloat(),(float)logic.executor.optionalVar(name).num());
            for (int i=1; i<=2; i++) {
                var t=sites[i];
                check("health-"+i,in.readFloat(),t.health);
                check("speed-"+i,in.readFloat(),t.timeScale());
                check("duration-"+i,in.readFloat(),Math.max(0,duration.getFloat(t)));
                check("active-"+i,in.readBoolean()?1:0,t.isAdded()?1:0);
                if (tick>=244 && i==1 && t.timeScale()==1) gaps++;
                if (!t.isAdded()) sleeping++;
                if (!t.isAdded() && t.timeScale()>1) paused++;
                if (t.timeScale()>1) accelerated++;
                if (t.health>(i==1?70:25)) repaired++;
            }
            frames++;
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Core.files = new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        try (var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"projector-turns.bin"))))) {
            String code=in.readUTF();
            for (trial=0; trial<32; trial++) replay(code,in);
            if (in.read()!=-1) throw new AssertionError("extra projector data");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK projector turns build="+Version.buildString()+" cases="+trial+" frames="+frames+
            " sleeping="+sleeping+" paused="+paused+" accelerated="+accelerated+" repaired="+repaired+" gaps="+gaps);
    }
}
