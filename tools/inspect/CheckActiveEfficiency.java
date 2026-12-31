import arc.Core;
import arc.math.geom.*;
import arc.util.Time;
import java.io.*;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.Block;

/** Compare sensor @efficiency after the power and active building groups have run. */
public final class CheckActiveEfficiency {
    static int blocks,steps,active,empty,saves;
    static final Map<String,Integer> errors=new LinkedHashMap<>();

    static Building restored(Building source,byte[] body) {
        var target=source.block.newBuilding().create(source.block,source.team);
        target.tile=source.tile;
        var input=new DataInputStream(new ByteArrayInputStream(body));
        target.readBase(arc.util.io.Reads.get(input));
        return target;
    }

    static void storedSample(Building source,int tick,DataInputStream in) throws IOException {
        int size=in.readInt();
        if (size==0) return;
        if (size<2 || size>65536) throw new AssertionError("size "+size);
        if (in.readByte()!=source.version()) throw new AssertionError("revision "+source.block);
        var rust=restored(source,in.readNBytes(size-1));
        float roundTrip=in.readFloat();
        boolean previous=source.enabled;
        if (tick!=7) source.enabled=!previous;
        var data=new ByteArrayOutputStream();
        source.writeBase(arc.util.io.Writes.get(new DataOutputStream(data)));
        source.enabled=previous;
        var actual=restored(source,data.toByteArray());
        if ((rust.enabled!=actual.enabled || rust.efficiency!=actual.efficiency
                || rust.optionalEfficiency!=actual.optionalEfficiency || roundTrip!=actual.efficiency)
                && errors.merge(source.block.name+".save",1,Integer::sum)==1)
            System.err.printf("save=%d %s tick=%d Rust=%s/%s reload=%s JAR=%s/%s%n",source.block.id,
                source.block.name,tick,rust.efficiency,rust.optionalEfficiency,roundTrip,actual.efficiency,actual.optionalEfficiency);
        saves++;
    }

    static void sample(Block block,DataInputStream in) throws IOException {
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        var cell=Vars.world.tile(15-(block.size-1)/2,16);
        var at=Vars.world.tile(16,16);
        cell.setBlock(Vars.content.block(306),Team.sharded,0);
        at.setBlock(block,Team.sharded,0);
        Vars.world.setGenerating(false);
        Team.sharded.data().buildingTree=new QuadTree<>(new Rect(0,0,256,256));
        for (var b : new Building[]{cell.build,at.build}) {
            b.updateProximity();
            Team.sharded.data().buildingTree.insert(b);
        }
        cell.build.power.status=0.5f;
        Time.setInternalTime(0);
        var exec=CheckLogicControl.executor(null);
        exec.privileged=true;
        var result=CheckLogicControl.num(-1);
        var read=new LExecutor.SenseI(CheckLogicControl.obj(at.build),result,CheckLogicControl.obj(LAccess.efficiency));
        for(int tick=0;tick<8;tick++){
            Time.delta=1;
            Time.update();
            Vars.state.updateId++;
            at.build.enabled=tick<3 || tick>=5;
            Groups.powerGraph.update();
            Groups.build.update();
            read.run(exec);
            float rust=in.readFloat(), actual=(float)result.num();
            if (result.isobj) empty++;
            if ((result.isobj ? !Float.isNaN(rust) || result.obj()!=null : Float.compare(rust,actual)!=0) && errors.merge(block.name,1,Integer::sum)==1)
                System.err.printf("block=%d %s tick=%d Rust=%s JAR=%s%n",block.id,block.name,tick,rust,actual);
            storedSample(at.build,tick,in);
            if (actual>0) active++;
            steps++;
        }
        blocks++;
    }
    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Core.files=new arc.mock.MockFiles();
        Vars.collisions=new mindustry.entities.EntityCollisions();
        Vars.fogControl=new FogControl();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"live-efficiency.bin"))))) {
            for(var b : Vars.content.blocks()) {
                if (b.id<21 || !b.update || !b.hasBuilding()) continue;
                if (in.readShort()!=b.id) throw new AssertionError("block "+b);
                try {sample(b,in);}
                catch (RuntimeException e) {throw new AssertionError("block "+b,e);}
            }
            if(in.read()!=-1) throw new AssertionError("trailing efficiency data");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK active efficiency build="+Version.buildString()+" blocks="+blocks+" steps="+steps+" active="+active+" nulls="+empty+" saves="+saves);
    }
}
