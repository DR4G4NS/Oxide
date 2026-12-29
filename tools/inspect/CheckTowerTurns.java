import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.Tile;
import mindustry.world.blocks.ConstructBlock;
import mindustry.world.blocks.defense.TargetDummy.TargetDummyBuild;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;

/** Compare live construction work and processor reads in every placement order. */
public final class CheckTowerTurns {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int trial,tick,frames,active,spawned,working,finished;

    static void check(String name,float jar,float rust){
        if(Float.floatToIntBits(jar)!=Float.floatToIntBits(rust) && errors.merge(name,1,Integer::sum)<=2)
            System.err.println("case="+trial+" tick="+tick+" "+name+" jar="+jar+" oxide="+rust);
    }

    static void replay(String program,DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        Vars.state=new GameState();
        Vars.state.rules.waves=false;
        Vars.state.rules.infiniteResources=in.readBoolean();
        Team.sharded.rules().infiniteResources=!Vars.state.rules.infiniteResources;
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32);
        for(int y=0;y<32;y++)for(int x=0;x<32;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        int[] blocks={252,419,443};
        int[] anchors={14<<16|15,10<<16|10,23<<16|14};
        var sites=new Building[3];
        for(int i=0;i<sites.length;i++){
            int j=in.readUnsignedByte();
            var t=Vars.world.tile(anchors[j]);
            t.setBlock(Vars.content.block(blocks[j]),Team.sharded,0);
            sites[j]=t.build;
            t.build.placed();
        }
        Vars.world.setGenerating(false);
        for(var b:sites)b.updateProximity();
        var tower=sites[0];
        var pad=(TargetDummyBuild)sites[1];
        var logic=(LogicBuild)sites[2];
        logic.updateCode(program);
        if(logic.executor.instructions.length!=8)throw new AssertionError("processor");
        var goals=new Tile[]{Vars.world.tile(6,19),Vars.world.tile(20,23),Vars.world.tile(25,8)};
        for(var t:goals)Team.sharded.data().plans.addFirst(
            new Teams.BlockPlan(t.x,t.y,(short)0,Blocks.copperWallLarge,null));
        for(tick=0;tick<320;tick++){
            Time.delta=in.readFloat();
            Time.update();
            Vars.state.tick=Time.time;
            Vars.state.updateId=trial*320+tick+1;
            tower.power.status=in.readFloat();
            tower.enabled=in.readBoolean();
            if(in.readBoolean())tower.liquids.set(Liquids.nitrogen,8);
            var before=pad.unit;
            if(in.readBoolean())before.remove();
            Vars.state.teams.updateTeamStats();
            Groups.unit.update();
            Groups.build.update();
            for(var name:new String[]{"progress","tank","targetX","targetY","dummyOn"})
                check(name,(float)logic.executor.optionalVar(name).num(),in.readFloat());
            check("efficiency",tower.efficiency,in.readFloat());
            check("nitrogen",tower.liquids.get(Liquids.nitrogen),in.readFloat());
            check("admission",tower.shouldConsumePower?1:0,in.readBoolean()?1:0);
            check("spawn",before!=pad.unit?1:0,in.readBoolean()?1:0);
            if(pad.unit==null||!pad.unit.isAdded())throw new AssertionError("dummy");
            if(tower.efficiency>0)active++;
            if(before!=pad.unit)spawned++;
            for(var t:goals){
                check("site",t.blockID(),in.readShort());
                if(t.block() instanceof ConstructBlock)working++;
                if(t.block()==Blocks.copperWallLarge)finished++;
            }
            frames++;
        }
    }

    public static void main(String[] args)throws Exception{
        CheckBuilderOrders.setup();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(
                Path.of(args[0],"tower-turns.bin"))))){
            String program=in.readUTF();
            for(trial=0;trial<24;trial++)replay(program,in);
            if(in.read()!=-1)throw new AssertionError("unexpected trailing data");
        }
        if(!errors.isEmpty())throw new AssertionError(errors);
        System.out.println("OK tower turns build="+Version.buildString()+" cases="+trial+" steps="+frames+
            " active="+active+" spawned="+spawned+" working="+working+" finished="+finished);
    }
}
