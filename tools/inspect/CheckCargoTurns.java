import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.blocks.units.UnitCargoLoader.UnitTransportSourceBuild;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;

/** Read a Manifold loader and a storage line from a running world processor. */
public final class CheckCargoTurns {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int trial,tick,frames,active,absent,created,shipped;

    static void check(DataInputStream in,String name,float actual) throws IOException {
        float rust=in.readFloat();
        if (Float.floatToIntBits(rust)!=Float.floatToIntBits(actual) && errors.merge(name,1,Integer::sum)<=2)
            System.err.println("trial="+trial+" tick="+tick+" "+name+" Rust="+rust+" JAR="+actual);
    }

    static void replay(String program,DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=false;
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        Groups.resize(-48,-48,352,352);
        int[] blocks={281,282,346,443};
        int[] anchors={10<<16|15,12<<16|10,15<<16|10,19<<16|15};
        var sites=new Building[4];
        for (int i=0;i<sites.length;i++) {
            int j=in.readUnsignedByte();
            var tile=Vars.world.tile(anchors[j]);
            tile.setBlock(Vars.content.block(blocks[j]),Team.sharded,0);
            sites[j]=tile.build;
            tile.build.placed();
        }
        Vars.world.setGenerating(false);
        for (var b : sites) b.updateProximity();
        Vars.state.rules.unitCap=8;
        Vars.state.rules.unitCapVariable=false;
        var logic=(LogicBuild)sites[3];
        logic.updateCode(program);
        if(logic.executor.instructions.length!=9)throw new AssertionError("processor");
        var loader=(UnitTransportSourceBuild)sites[0];
        loader.buildProgress=0.8125f;
        var gas=Vars.content.liquid(9);
        loader.liquids.set(gas,100);
        var graphite=Vars.content.item(3);
        Time.time=0;
        Time.setInternalTime(0);
        for(tick=0;tick<540;tick++){
            Time.delta=in.readFloat();
            Time.update();
            Vars.state.updateId++;
            loader.power.status=in.readFloat();
            loader.enabled=in.readBoolean();
            if(tick==53)loader.applySlowdown(0.5f,35.25f);
            if(tick==220 && loader.unit!=null)loader.unit.remove();
            if(tick==0||tick==245)sites[1].items.set(graphite,100);
            boolean had=loader.unit!=null;
            Groups.build.update();
            for(var name:new String[]{"rate","made","fuel","pending","stored","absent"}){
                float value=(float)logic.executor.optionalVar(name).num();
                check(in,name,value);
                if(value>0&&name.equals("rate"))active++;
                if(value>0&&name.equals("absent"))absent++;
            }
            check(in,"progress",loader.buildProgress);
            check(in,"nitrogen",loader.liquids.get(gas));
            if((loader.unit!=null)!=in.readBoolean())throw new AssertionError("drone "+trial+"/"+tick);
            if(!had&&loader.unit!=null)created++;
            for(int i=1;i<=2;i++){
                int n=sites[i].items.get(graphite);
                if(in.readInt()!=n)throw new AssertionError("graphite "+trial+"/"+tick+"/"+i+" "+n);
                if(i==2&&tick==539)shipped+=n;
            }
            frames++;
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckPathfinder.init(32,32);
        Vars.collisions=new mindustry.entities.EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.graphics=new arc.mock.MockGraphics();
        Core.camera=new arc.graphics.Camera();
        Core.files=new arc.mock.MockFiles();
        Vars.fogControl=new FogControl();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"cargo-turns.bin"))))) {
            String program=in.readUTF();
            for (trial=0;trial<12;trial++) replay(program,in);
            if (in.read()!=-1) throw new AssertionError("unexpected trailing data");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK cargo turns build="+Version.buildString()+" cases="+trial+" steps="+frames+
            " powered="+active+" absent="+absent+" created="+created+" shipped="+shipped);
    }
}
