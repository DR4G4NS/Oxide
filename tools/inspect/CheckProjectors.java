import arc.math.Mathf;
import arc.math.Rand;
import arc.math.geom.QuadTree;
import arc.math.geom.Rect;
import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.world.blocks.defense.MendProjector.MendBuild;
import mindustry.world.blocks.defense.OverdriveProjector.OverdriveBuild;
import mindustry.world.consumers.ConsumeItems;

/** Compare the four pulse sources, including local time, power and suppression. */
public final class CheckProjectors {
    static int tick, block, snapshots;
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static DataInputStream in;
    static void mismatch(String key,Object rust,Object jar) {
        if (errors.merge(key,1,Integer::sum)<=3)
            System.err.println(block+" tick="+tick+" "+key+" Rust="+rust+" JAR="+jar);
    }
    static void check(String key,float actual) throws IOException {
        float rust=in.readFloat();
        if (rust!=actual) mismatch(key,rust,actual);
    }
    static void run() throws Exception {
        block=in.readShort();
        var kind=Vars.content.block(block);
        var tile=Vars.world.tile(48,48);
        Mathf.rand.setSeed(1111);
        tile.setBlock(kind,Team.sharded,0);
        var t=tile.build;
        var items=(ConsumeItems)kind.findConsumer(c -> c instanceof ConsumeItems);
        // The trace starts after constructing the source. Target fixtures
        // already exist on the Rust side and may allocate their own timers.
        long source0=Mathf.rand.seed0,source1=Mathf.rand.seed1;
        var targets=new Building[5];
        Team.sharded.data().buildingTree=new QuadTree<>(new Rect(0,0,1024,1024));
        for (int i=0;i<targets.length;i++) {
            var b=Vars.content.block(in.readShort());
            var team=Team.get(in.readUnsignedByte());
            float x=in.readFloat(),y=in.readFloat();
            var cell=Vars.world.tileWorld(x,y);
            cell.setBlock(b,team,0);
            targets[i]=cell.build;
            targets[i].health=70f;
            if (team==Team.sharded) Team.sharded.data().buildingTree.insert(targets[i]);
        }
        Mathf.rand.setState(source0,source1);
        var duration=Building.class.getDeclaredField("timeScaleDuration");
        duration.setAccessible(true);
        Time.clear();
        Time.time=240;
        Time.setInternalTime(240);
        for (tick=1;tick<=960;tick++) {
            Time.update();
            t.power.status=in.readFloat();
            t.enabled=in.readBoolean();
            t.healSuppressionTime=in.readBoolean()?Time.time+0.5f:-1;
            if (in.readBoolean()) t.applyBoost(1.5f,1.5f);
            if (tick==71||tick==401||tick==750) for (var stack:items.items) t.items.add(stack.item,1);
            for (var b:targets) b.update();
            t.update();
            if (t instanceof MendBuild m) {
                check("heat",m.heat);
                check("phase",m.phaseHeat);
                check("charge",m.charge);
            } else {
                var o=(OverdriveBuild)t;
                check("heat",o.heat);
                check("phase",o.phaseHeat);
                check("charge",o.charge);
            }
            check("efficiency",t.efficiency);
            check("optional",t.optionalEfficiency);
            if (t instanceof OverdriveBuild o) check("item timer",o.useProgress);
            for (int id:new int[]{9,11}) {
                int count=in.readInt();
                if (count!=t.items.get(id)) mismatch("inventory",count,t.items.get(id));
            }
            for (int i=0;i<targets.length;i++) {
                var b=targets[i];
                check("health-"+i,b.health);
                check("speed-"+i,b.timeScale());
                check("duration-"+i,Math.max(0,duration.getFloat(b)));
            }
            if (in.readLong()!=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong()) mismatch("random",1,0);
            if (tick==1||tick%80==0) {
                byte[] expected=in.readNBytes(in.readInt());
                var bytes=new ByteArrayOutputStream();
                t.writeSync(Writes.get(new DataOutputStream(bytes)));
                if (!Arrays.equals(expected,bytes.toByteArray())) {
                    var hex=HexFormat.of();
                    mismatch("sync",hex.formatHex(expected),hex.formatHex(bytes.toByteArray()));
                }
                snapshots++;
            }
        }
        for (var b:targets) b.tile.setAir();
        tile.setAir();
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Vars.world.resize(128,128).fill();
        try (var data=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"projectors.bin"))))) {
            in=data;
            for (int i=0;i<4;i++) run();
            if (data.read()!=-1) throw new AssertionError("trailing projector data");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK projectors build="+Version.buildString()+" ticks=3840 snapshots="+snapshots);
    }
}
