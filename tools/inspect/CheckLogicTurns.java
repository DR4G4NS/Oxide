import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Items;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.GlobalVars;
import mindustry.world.blocks.logic.LogicBlock.*;
import mindustry.world.blocks.sandbox.ItemSource.ItemSourceBuild;

/** Compare a processor reading and switching a real belt during Groups.build.update. */
public final class CheckLogicTurns {
    static final int[][] pos = {{10,8},{11,11},{12,11},{14,11},{10,15}};
    static final String[] keys = {"carried","stock","was","loops"};
    static final Map<String,Integer> errors = new LinkedHashMap<>();
    static int trial, tick, deliveries, sleep, readings, disabled;

    static void compare(String field, double rust, double official) {
        if (rust == official) return;
        if (errors.merge(field, 1, Integer::sum) < 4)
            System.err.println("case="+trial+" tick="+tick+" "+field+" Rust="+rust+" JAR="+official);
    }

    static void replay(String code, DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Vars.state = new GameState();
        Vars.indexer = new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        int[] blocks = {257,412,257,346,in.readShort()};
        int[] order = new int[5];
        var sites = new Building[5];
        for (int i=0; i<sites.length; i++) {
            int j = order[i] = in.readUnsignedByte();
            var t = Vars.world.tile(pos[j][0],pos[j][1]);
            t.setBlock(Vars.content.block(blocks[j]),Team.sharded,0);
            sites[j] = t.build;
            t.build.placed();
        }
        Vars.world.setGenerating(false);
        for (var b : sites) b.updateProximity();
        var cpu = (LogicBuild)sites[4];
        cpu.links.add(new LogicLink(12,11,"conveyor1",true));
        cpu.links.add(new LogicLink(14,11,"vault1",true));
        cpu.updateCode(code);
        if (cpu.executor.instructions.length != 8) throw new AssertionError("processor program");
        Time.setInternalTime(0);
        for (tick=0; tick<144; tick++) {
            Time.delta = in.readFloat();
            Time.update();
            ((ItemSourceBuild)sites[1]).outputItem = in.readBoolean() ? Items.copper : null;
            Groups.build.update();
            for (String key : keys) {
                compare(key,in.readInt(),cpu.executor.optionalVar(key).num());
                readings++;
            }
            compare("accumulator",in.readFloat(),cpu.accumulator);
            compare("belt",in.readInt(),sites[2].items.total());
            compare("enabled",in.readUnsignedByte(),sites[2].enabled ? 1 : 0);
            compare("vault",in.readInt(),sites[3].items.get(Items.copper));
            if (!sites[2].enabled) disabled++;
            for (int j : order) {
                int slot = Groups.build.rawSeq().indexOf(sites[j],true);
                compare("slot"+j,in.readInt(),slot);
                if (j==0 && slot<0) sleep++;
            }
        }
        deliveries += sites[3].items.get(Items.copper);
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        Core.files = new arc.mock.MockFiles();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"logic-turns.bin"))))) {
            String code = in.readUTF();
            for (trial=0; trial<24; trial++) replay(code,in);
            if (in.read()!=-1) throw new AssertionError("extra logic turns");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        CheckLogicEdits.check(Path.of(args[0]));
        CheckRotationTurns.check(Path.of(args[0]));
        System.out.println("OK logic turns build="+Version.buildString()+" cases="+trial+" ticks="+(trial*144)
            +" variables="+readings+" deliveries="+deliveries+" disabled="+disabled+" asleep="+sleep);
    }
}
