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
import mindustry.world.blocks.defense.AutoDoor.AutoDoorBuild;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;
import mindustry.world.blocks.power.PowerGraph;

/** A diode and a blast door change state on either side of a processor. */
public final class CheckUtilities {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int trial,tick,frames,open,transfers,locked,off;

    static void check(String field,float actual,float rust){
        if(Float.compare(actual,rust)!=0 && errors.merge(field,1,Integer::sum)<=2)
            System.err.println("case="+trial+" tick="+tick+" "+field+" jar="+actual+" oxide="+rust);
    }

    static void replay(String program,DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        Vars.state=new GameState();
        Vars.state.rules.waves=false;
        Vars.state.rules.unitCap=1000;
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        Groups.resize(-48,-48,352,352);
        int[] blocks={306,306,305,239,443};
        int[] columns={10,12,11,16,21};
        var sites=new Building[5];
        for(int i=0;i<sites.length;i++){
            int j=in.readUnsignedByte();
            var t=Vars.world.tile(columns[j],12);
            t.setBlock(Vars.content.block(blocks[j]),Team.sharded,0);
            sites[j]=t.build;
            t.build.placed();
        }
        Vars.world.setGenerating(false);
        for(var b:sites)b.updateProximity();
        for(int i=0;i<2;i++)new PowerGraph(true).add(sites[i]);
        var diode=sites[2];
        var door=(AutoDoorBuild)sites[3];
        var logic=(LogicBuild)sites[4];
        logic.updateCode(program);
        if(logic.executor.instructions.length!=8)throw new AssertionError("processor");
        var u=Vars.content.unit(0).create(Team.sharded);
        u.set(128,96);
        u.add();
        for(tick=0;tick<480;tick++) {
            Time.delta=in.readFloat();
            Time.update();
            Vars.state.tick=Time.time;
            Vars.state.updateId=trial*480+tick+1;
            u.set(in.readFloat(),96);
            diode.rotation=in.readBoolean()?2:0;
            diode.enabled=in.readBoolean();
            door.enabled=in.readBoolean();
            Vars.state.teams.updateTeamStats();
            for(int i=0;i<2;i++){
                float value=in.readFloat();
                if(value>=0)sites[i].power.status=value;
                sites[i].power.graph.update();
            }
            Groups.build.update();
            for(var name:new String[]{"back","front","open","solid"})
                check(name,(float)logic.executor.optionalVar(name).num(),in.readFloat());
            check("door",door.open?1:0,in.readBoolean()?1:0);
            if(door.open)open++;
            if(!door.enabled)locked++;
            if(!diode.enabled)off++;
            for(int i=0;i<2;i++){
                float value=sites[i].power.status;
                check("battery"+i,value,in.readFloat());
                if(value>0.125f && value<0.875f)transfers++;
            }
            frames++;
        }
    }

    public static void main(String[]args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Vars.pathfinder=new mindustry.ai.Pathfinder();
        Vars.controlPath=new mindustry.ai.ControlPathfinder();
        Core.files=new arc.mock.MockFiles();
        Vars.fogControl=new FogControl();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(
                Path.of(args[0],"utilities.bin"))))){
            String program=in.readUTF();
            for(trial=0;trial<12;trial++)replay(program,in);
            if(in.read()!=-1)throw new AssertionError("trailing data");
        }
        if(!errors.isEmpty())throw new AssertionError(errors);
        System.out.println("OK utilities build="+Version.buildString()+" layouts="+trial+
            " steps="+frames+" open="+open+" levels="+transfers+" locked="+locked+" off="+off);
    }
}
