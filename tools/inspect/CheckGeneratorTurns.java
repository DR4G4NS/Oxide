import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Liquids;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.sandbox.ItemSource.ItemSourceBuild;

/** Run complete PowerGraphUpdater and building turns, including the first empty frame. */
public final class CheckGeneratorTurns {
    static final Map<String,Integer> errors = new LinkedHashMap<>();
    static int layout, tick, generated, lit, stored, snapshots;

    static void equal(String field, float rust, float actual) {
        if (Float.compare(rust,actual)==0) return;
        if (errors.merge(field,1,Integer::sum)<=5)
            System.err.println("layout="+layout+" tick="+tick+" "+field+" Rust="+rust+" JAR="+actual);
    }

    static void grid(DataInputStream in) throws IOException {
        Groups.clear();
        Time.clear();
        Vars.state = new GameState();
        Vars.indexer = new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(40,40).fill();
        int block = in.readShort(), fuel = in.readShort();
        var sites = new Building[4];
        int[] ids = {412,block,in.readShort(),420};
        for (int j=0; j<4; j++) {
            int i = in.readUnsignedByte();
            var t = Vars.world.tile(in.readInt());
            t.setBlock(Vars.content.block(ids[i]), Team.sharded, 0);
            t.build.placed();
            sites[i] = t.build;
        }
        Vars.world.setGenerating(false);
        for (var b : sites) b.updateProximity();
        var inlet = (ItemSourceBuild)sites[0];
        var generator = sites[1];
        var bank = sites[2];
        var lamp = sites[3];
        if (bank.power.graph!=generator.power.graph || lamp.power.graph!=bank.power.graph)
            throw new AssertionError("disconnected circuit");
        bank.power.status = in.readFloat();
        Time.time = 0;
        Time.setInternalTime(0);
        for (tick=0; tick<300; tick++) {
            Time.delta = in.readFloat();
            Time.update();
            Vars.state.updateId++;
            inlet.outputItem = in.readBoolean() ? Vars.content.item(fuel) : null;
            generator.enabled = in.readBoolean();
            lamp.enabled = in.readBoolean();
            Vars.state.rules.solarMultiplier = in.readFloat();
            if (block==315 || block==316) generator.liquids.set(Liquids.cryofluid,10);
            Groups.powerGraph.update();
            Groups.build.update();
            equal("stock",in.readInt(),fuel<0 ? 0 : generator.items.get(Vars.content.item(fuel)));
            equal("production",in.readFloat(),generator.getPowerProduction());
            equal("battery",in.readFloat(),bank.power.status);
            equal("consumer",in.readFloat(),lamp.power.status);
            if (block==316) equal("ignition",in.readFloat(),generator.power.status);
            for (var field : CheckGrid.fields) equal(field.name(),in.readFloat(),(float)bank.sense(field));
            if (generator.getPowerProduction()>0) generated++;
            if (lamp.power.status>0) lit++;
            if (bank.power.status>0) stored++;
            if ((tick+1)%75==0) {
                var bytes = new ByteArrayOutputStream();
                bank.writeSync(Writes.get(new DataOutputStream(bytes)));
                var body = in.readNBytes(in.readUnsignedShort());
                if (!Arrays.equals(body,bytes.toByteArray())) {
                    if (errors.merge("snapshot",1,Integer::sum)<=4) {
                        var hex = HexFormat.of();
                        System.err.println("layout="+layout+" tick="+tick+" Rust="+hex.formatHex(body)
                            +" JAR="+hex.formatHex(bytes.toByteArray()));
                    }
                }
                snapshots++;
            }
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"generator-turns.bin"))))) {
            for (layout=0; layout<24; layout++) grid(in);
            if (in.read()!=-1) throw new AssertionError("extra grid steps");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK generator turns build="+Version.buildString()+" layouts="+layout+" steps="+(layout*300)
            +" generated="+generated+" lit="+lit+" stored="+stored+" snapshots="+snapshots);
    }
}
