import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.gen.*;

/** Change ingredients before grid update and measure both the request and the subsequent consumption. */
public final class CheckConsumerTurns {
    static final Map<String,Integer> errors = new LinkedHashMap<>();
    static int block, tick, admitted, working, partial;
    static void equal(String field,float rust,float actual) {
        if (Float.compare(rust,actual)==0) return;
        String key=block+"."+field;
        if (errors.merge(key,1,Integer::sum)<=2)
            System.err.println(key+" tick="+tick+" Rust="+rust+" JAR="+actual);
    }

    static void line(DataInputStream in)throws IOException {
        Groups.clear();
        Time.clear();
        Vars.state = new GameState();
        Vars.indexer = new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(40,40).fill();
        block = in.readShort();
        var panel = CheckGrid.place(17,313);
        var bank = CheckGrid.place(18,306);
        var machine = CheckGrid.place(in.readInt() >> 16,block);
        Vars.world.setGenerating(false);
        for (var b:new Building[]{panel,bank,machine}) b.updateProximity();
        if (bank.power.graph!=panel.power.graph || machine.power.graph!=bank.power.graph)
            throw new AssertionError("disconnected consumer "+block);
        bank.power.status = in.readFloat();
        Time.time = 0;
        Time.setInternalTime(0);
        for (tick=0; tick<180; tick++) {
            Time.delta = in.readFloat();
            Time.update();
            Vars.state.updateId++;
            machine.enabled = in.readBoolean();
            if (machine.items!=null) machine.items.clear();
            if (machine.liquids!=null) machine.liquids.clear();
            for (int i=in.readUnsignedByte(); i>0; i--)
                machine.items.set(Vars.content.item(in.readShort()),in.readInt());
            for (int i=in.readUnsignedByte(); i>0; i--)
                machine.liquids.set(Vars.content.liquid(in.readShort()),in.readFloat());
            Groups.powerGraph.update();
            Groups.build.update();
            equal("admission",in.readBoolean()?1:0,machine.shouldConsumePower?1:0);
            equal("efficiency",in.readFloat(),machine.efficiency);
            equal("supply",in.readFloat(),machine.power.status);
            equal("battery",in.readFloat(),bank.power.status);
            for (var field : CheckGrid.fields) equal(field.name(),in.readFloat(),(float)bank.sense(field));
            if (machine.shouldConsumePower) admitted++;
            if (machine.efficiency>0) working++;
            if (machine.power.status>0 && machine.power.status<1) partial++;
        }
    }

    public static void main(String[] args)throws Exception {
        Version.init();
        CheckLogicControl.init();
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"consumer-turns.bin"))))) {
            for (int i=0; i<16; i++) line(in);
            if (in.read()!=-1) throw new AssertionError("trailing consumer steps");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK consumer turns build="+Version.buildString()+" layouts=16 steps=2880 admitted="+admitted
            +" working="+working+" partial="+partial);
    }
}
