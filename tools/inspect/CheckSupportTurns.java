import arc.Core;
import arc.math.geom.QuadTree;
import arc.math.geom.Rect;
import arc.struct.IntFloatMap;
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
import mindustry.world.blocks.defense.*;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;

/** Interleave two regenerative fields, an injured radar, a shield wall and mlog. */
public final class CheckSupportTurns {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int trial,tick,frames,wallPower,radarPower,repaired,announced;

    static void check(DataInputStream in,String name,float actual) throws IOException {
        float rust=in.readFloat();
        if (Float.floatToIntBits(rust)!=Float.floatToIntBits(actual) && errors.merge(name,1,Integer::sum)<=2)
            System.err.println("trial="+trial+" tick="+tick+" "+name+" Rust="+rust+" JAR="+actual);
    }

    static void admission(DataInputStream in,Building b) throws IOException {
        if(in.readBoolean()!=b.shouldConsumePower)
            throw new AssertionError("power admission "+trial+"/"+tick+"/"+b.block.name);
    }

    static void replay(String program,DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        var pending=RegenProjector.class.getDeclaredField("mendMap");
        pending.setAccessible(true);
        ((IntFloatMap)pending.get(null)).clear();
        int[] blocks={253,253,244,251,443};
        int[] anchors={10 << 16 | 15,12 << 16 | 10,14 << 16 | 15,17 << 16 | 13,19 << 16 | 15};
        var sites=new Building[5];
        for (int i=0;i<sites.length;i++) {
            int j=in.readUnsignedByte();
            var tile=Vars.world.tile(anchors[j]);
            tile.setBlock(Vars.content.block(blocks[j]),Team.sharded,0);
            sites[j]=tile.build;
            tile.build.placed();
        }
        Vars.world.setGenerating(false);
        Team.sharded.data().buildingTree=new QuadTree<>(new Rect(0,0,256,256));
        for (var b : sites) {
            b.updateProximity();
            Team.sharded.data().buildingTree.insert(b);
        }
        var gas=Vars.content.liquid(8);
        ((RegenProjector.RegenProjectorBuild)sites[0]).totalTime=998f;
        sites[0].items.add(Vars.content.item(11),3);
        var wall=(ShieldWall.ShieldWallBuild)sites[2];
        var radar=(Radar.RadarBuild)sites[3];
        var logic=(LogicBuild)sites[4];
        logic.updateCode(program);
        if (logic.executor.instructions.length!=8) throw new AssertionError("processor");
        Time.setInternalTime(0);
        for (tick=0;tick<320;tick++) {
            Time.delta=in.readFloat();
            Time.update();
            Vars.state.updateId=trial*320+tick+1;
            for (int i=0;i<4;i++) {
                sites[i].power.status=in.readFloat();
                sites[i].enabled=in.readBoolean();
                if (tick==53) sites[i].applySlowdown(0.5f,35.25f);
            }
            if (tick==0 || tick==190) {
                for (int i=0;i<2;i++) sites[i].liquids.set(gas,10);
                wall.health=300;
                wall.shield=35;
                wall.breakTimer=8.5f;
                radar.health=30;
            }
            Groups.build.update();
            for (var name : new String[]{"wallhp","walluse","radarhp","radaruse","turns"})
                check(in,name,(float)logic.executor.optionalVar(name).num());
            if (logic.executor.optionalVar("walluse").num()>0) wallPower++;
            if (logic.executor.optionalVar("radaruse").num()>0) radarPower++;
            for (int i=0;i<2;i++) {
                admission(in,sites[i]);
                var p=(RegenProjector.RegenProjectorBuild)sites[i];
                check(in,"regen hp",p.health);
                check(in,"hydrogen",p.liquids.get(gas));
                check(in,"warmup",p.warmup);
                check(in,"elapsed",p.totalTime);
            }
            admission(in,wall);
            check(in,"wall",wall.health);
            check(in,"shield",wall.shield);
            check(in,"timer",wall.breakTimer);
            admission(in,radar);
            check(in,"radar",radar.health);
            check(in,"progress",radar.progress);
            check(in,"smooth",radar.smoothEfficiency);
            check(in,"radius",radar.lastRadius);
            if (wall.health>300) repaired++;
            if (radar.lastRadius>0) announced++;
            frames++;
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Core.files=new arc.mock.MockFiles();
        Vars.fogControl=new FogControl();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"support-turns.bin"))))) {
            String program=in.readUTF();
            for (trial=0;trial<12;trial++) replay(program,in);
            if (in.read()!=-1) throw new AssertionError("unexpected trailing data");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK support turns build="+Version.buildString()+" layouts="+trial+" steps="+frames+
            " clocks="+(frames*2)+" wall="+wallPower+" radar="+radarPower+" repairs="+repaired+" notices="+announced);
    }
}
