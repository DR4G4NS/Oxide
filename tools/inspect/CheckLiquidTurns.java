import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Liquids;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.sandbox.LiquidSource.LiquidSourceBuild;

/** Compare placements, conduit timers, wake order and pressure in one Groups.build update. */
public final class CheckLiquidTurns {
    static final Map<String,Integer> errors = new LinkedHashMap<>();
    static int layout, tick, asleep, wakes, wet, snapshots;

    static void equal(String field, int i, float rust, float actual) {
        if (Float.compare(rust,actual)==0) return;
        if (errors.merge(field,1,Integer::sum)<=6)
            System.err.println("layout="+layout+" tick="+tick+" position="+i+" "+field+" Rust="+rust+" JAR="+actual);
    }

    static void line(DataInputStream in) throws IOException {
        Groups.clear();
        Time.clear();
        Vars.state = new GameState();
        Vars.indexer = new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(40,40).fill();
        int pipe = in.readShort();
        int rotation = in.readUnsignedByte();
        var sites = new Building[5];
        for (int j=0; j<5; j++) {
            int i = in.readUnsignedByte();
            var t = Vars.world.tile(in.readInt());
            t.setBlock(Vars.content.block(i==0 ? 414 : i==4 ? 289 : pipe),Team.sharded,rotation);
            t.build.placed();
            sites[i] = t.build;
        }
        Vars.world.setGenerating(false);
        for (var b : sites) b.updateProximity();
        sites[4].enabled = false;
        Time.time = 0;
        Time.setInternalTime(0);
        boolean[] sleeping = new boolean[sites.length];
        for (tick=0; tick<480; tick++) {
            Time.delta = in.readFloat();
            Time.update();
            ((LiquidSourceBuild)sites[0]).source = in.readBoolean() ? Liquids.water : null;
            sites[2].enabled = in.readBoolean();
            if (in.readBoolean()) sites[4].liquids.set(Liquids.water,0);
            Groups.build.update();
            for (int i=0; i<sites.length; i++) {
                int slot = Groups.build.rawSeq().indexOf(sites[i],true);
                float water = sites[i].liquids.get(Liquids.water);
                equal("slot",i,in.readInt(),slot);
                equal("volume",i,in.readFloat(),water);
                if (slot<0) asleep++;
                if (sleeping[i] && slot>=0) wakes++;
                if (i==4 && water>0) wet++;
                sleeping[i] = slot<0;
            }
            if ((tick+1)%120==0) {
                var stream = new DataInputStream(new ByteArrayInputStream(in.readNBytes(in.readUnsignedShort())));
                var block = sites[4].block;
                var read = block.newBuilding().create(block,Team.sharded);
                read.readSync(Reads.get(stream),read.version());
                if (stream.available()!=0) throw new AssertionError("partial snapshot");
                equal("snapshot",4,read.liquids.get(Liquids.water),sites[4].liquids.get(Liquids.water));
                snapshots++;
            }
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"liquid-turns.bin"))))) {
            for (layout=0; layout<24; layout++) line(in);
            if (in.read()!=-1) throw new AssertionError("extra pressure steps");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK liquid turns build="+Version.buildString()+" layouts="+layout+" steps="+(layout*480)
            +" asleep="+asleep+" wakes="+wakes+" wet="+wet+" snapshots="+snapshots);
    }
}
