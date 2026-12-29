import arc.Core;
import arc.math.Mathf;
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

/** Read repairs and charge from the processor's own slot in Groups.build. */
public final class CheckStationTurns {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int trial,tick,frames,healed;
    static final int[] active=new int[4];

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
        Mathf.rand.setSeed(641);
        int[] blocks={384,385,397,254,443};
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
        for (var b : sites) b.updateProximity();
        var unit=Vars.content.unit(0).create(Team.sharded);
        unit.set(120,112);
        unit.id=700;
        unit.add();
        if(!unit.isValid())throw new AssertionError("invalid patient");
        var liquid=new int[]{0,0,7,10};
        var logic=(LogicBuild)sites[4];
        logic.updateCode(program);
        if (logic.executor.instructions.length!=11) throw new AssertionError("processor");
        Time.time=0;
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
                sites[1].liquids.set(Vars.content.liquid(0),20);
                sites[2].liquids.set(Vars.content.liquid(7),6);
                sites[3].liquids.set(Vars.content.liquid(10),2);
            }
            unit.set(in.readFloat(),112);
            unit.health=12;
            Vars.state.tick=Time.time;
            Vars.state.teams.updateTeamStats();
            Groups.build.update();
            int index=0;
            for(var name:new String[]{"beam","cooled","radiant","wave","gas","supply"}){
                float value=(float)logic.executor.optionalVar(name).num();
                check(in,name,value);
                if(index<4 && value>0) active[index]++;
                index++;
            }
            check(in,"health",unit.health);
            if(unit.health>12)healed++;
            for(int i=0;i<4;i++){
                if(in.readBoolean()!=sites[i].shouldConsumePower)
                    throw new AssertionError("power admission "+trial+"/"+tick+"/"+i);
                check(in,"efficiency"+i,sites[i].efficiency);
                if(i!=0)check(in,"liquid"+i,sites[i].liquids.get(Vars.content.liquid(liquid[i])));
                if(i==3)check(in,"charge",((ShockwaveTower.ShockwaveTowerBuild)sites[i]).reloadCounter);
            }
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
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"station-turns.bin"))))) {
            String program=in.readUTF();
            for (trial=0;trial<12;trial++) replay(program,in);
            if (in.read()!=-1) throw new AssertionError("unexpected trailing data");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK station turns build="+Version.buildString()+" cases="+trial+" steps="+frames+
            " healed="+healed+" active="+Arrays.toString(active));
    }
}
