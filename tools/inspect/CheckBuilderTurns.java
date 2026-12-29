import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.*;
import mindustry.core.GameState;
import mindustry.core.Version;
import mindustry.entities.units.BuildPlan;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.GlobalVars;
import mindustry.world.Tile;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Interleave a connected builder and a world processor with the official group order. */
final class CheckBuilderTurns {
    static final String[] vars={"tearing","fraction","glass","plastic"};
    static int errors;
    static void compare(DataInputStream in,int tick,String label,float expected)throws IOException{
        float actual=in.readFloat();
        if(actual!=expected && ++errors<=8)
            System.err.printf("tick=%d %s Oxide=%s JAR=%s%n",tick,label,actual,expected);
    }
    static CoreBuild newWorld(){
        Groups.clear();
        Vars.state=new GameState();
        Vars.state.rules.waves=false;
        Vars.indexer=new BlockIndexer();
        for(int y=0;y<144;y++)for(int x=0;x<144;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var start=Vars.world.tile(40,100);
        start.setBlock(Blocks.coreShard,Team.sharded,0);
        var core=(CoreBuild)start.build;
        Vars.indexer.addIndex(start);
        Vars.state.teams.registerCore(core);
        core.storageCapacity=4000;
        core.items.set(Items.metaglass,100);
        core.items.set(Items.plastanium,100);
        return core;
    }
    static int completed;
    static void pairs(DataInputStream in)throws Exception{
        var start=Vars.world.tile(40,100);
        var core=(CoreBuild)start.build;
        Groups.unit.copy().each(Unit::remove);
        for(int layout=0;layout<6;layout++){
            int[] targets={44,layout>=3 ? 44:48};
            for(int x:new int[]{44,48})Vars.world.tile(x,104).setAir();
            core.items.set(Items.copper,1);
            var leaving=UnitTypes.alpha.create(Team.sharded);
            if(layout%3==2)leaving.add();
            for(int index=0;index<2;index++){
                int i=layout%3==1?1-index:index;
                var pilot=Player.create();
                var alpha=UnitTypes.alpha.create(Team.sharded);
                alpha.id=i==0?800:100;
                alpha.set(320f+16f*i,800f);
                alpha.add();
                pilot.team(Team.sharded);
                pilot.unit(alpha);
                alpha.addBuild(new BuildPlan(targets[i],104,0,Blocks.copperWall));
            }
            if(layout%3==2)leaving.remove();
            for(int t=1;t<=192;t++){
                if(t==65||t==129)core.items.add(Items.copper,6);
                Groups.unit.each(Unit::updateBuildLogic);
                Groups.build.update();
                int paid=in.readInt();
                if(paid!=core.items.get(Items.copper)&&++errors<=8)
                    System.err.printf("pair=%d tick=%d copper Oxide=%d JAR=%d%n",layout,t,paid,core.items.get(Items.copper));
                for(int x:targets){
                    var tile=Vars.world.tile(x,104);
                    int kind=in.readInt();
                    if(kind!=tile.block().id && ++errors<=8)
                        System.err.printf("pair=%d tick=%d x=%d block Oxide=%d JAR=%s%n",layout,t,x,kind,tile.block());
                    boolean solid=tile.block()==Blocks.copperWall;
                    float progress=tile.build instanceof mindustry.world.blocks.ConstructBlock.ConstructBuild b ? b.progress : solid?1f:0f;
                    compare(in,t,"pair="+layout+" x="+x,progress);
                    if(t==192&&solid)completed++;
                }
            }
            Groups.unit.copy().each(Unit::remove);
        }
    }
    static int split;
    static void tower(DataInputStream in,String code)throws Exception{
        newWorld();
        var early=Vars.world.tile(39,104);
        early.setBlock(Blocks.worldProcessor,Team.sharded,0);
        var first=(LogicBuild)early.build;
        first.updateCode(code);
        var site=Vars.world.tile(51,100);
        site.setBlock(Vars.content.block(252),Team.sharded,0);
        var tower=(mindustry.world.blocks.defense.BuildTurret.BuildTurretBuild)site.build;
        var sensor=Vars.world.tile(55,104);
        sensor.setBlock(Blocks.worldProcessor,Team.sharded,0);
        var last=(LogicBuild)sensor.build;
        last.updateCode(code);
        var owner=Player.create();
        owner.team(Team.sharded);
        owner.unit(tower.unit());
        tower.unit().addBuild(new BuildPlan(44,104,0,Blocks.plastaniumWallLarge));
        for(int tick=0;tick<=160;tick++){
            tower.power.status=tick%48<9?0f:tick%48<23?.5f:1f;
            tower.liquids.set(Liquids.nitrogen,10f);
            Groups.build.update();
            if(tick==0)continue;
            for(var sensorBuild:new LogicBuild[]{first,last}){
                for(String name:new String[]{"fraction","glass","plastic"})
                    compare(in,tick,(sensorBuild==first?"first ":"last ")+name,sensorBuild.executor.optionalVar(name).numf());
            }
            if(first.executor.optionalVar("fraction").numf()!=last.executor.optionalVar("fraction").numf())split++;
        }
    }
    public static void main(String[] args)throws Exception{
        CheckBuilderOrders.setup();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        var core=newWorld();
        var ship=UnitTypes.alpha.create(Team.sharded);
        ship.set(core);
        ship.add();
        var owner=Player.create();
        owner.team(Team.sharded);
        owner.unit(ship);
        var sensor=Vars.world.tile(39,104);
        sensor.setBlock(Blocks.worldProcessor,Team.sharded,0);
        var logic=(LogicBuild)sensor.build;
        int demolishing=0,active=0;
        try(var in=new DataInputStream(Files.newInputStream(Path.of(args[0],"builder-turns.bin")))){
            String program=in.readUTF();
            logic.updateCode(program);
            if(logic.executor.instructions.length!=7)throw new AssertionError("processor");
            Time.delta=1f;
            for(int tick=0;tick<=540;tick++){
                switch(tick){
                    case 1,161,321 -> {ship.clearBuilding();ship.addBuild(new BuildPlan(44,104,0,Blocks.plastaniumWallLarge));}
                    case 121,281,501 -> {ship.clearBuilding();ship.addBuild(new BuildPlan(44,104));}
                }
                ship.updateBuildLogic();
                Groups.build.update();
                if(tick==0)continue;
                for(String name:vars)compare(in,tick,name,logic.executor.optionalVar(name).numf());
                compare(in,tick,"paid-glass",core.items.get(Items.metaglass));
                compare(in,tick,"paid-plastic",core.items.get(Items.plastanium));
                demolishing+=logic.executor.optionalVar("tearing").numi();
                if(logic.executor.optionalVar("fraction").numf()>0)active++;
            }
            pairs(in);
            tower(in,program);
            if(in.read()!=-1 || errors!=0 || demolishing==0 || active==0)
                throw new AssertionError("errors="+errors+" active="+active+" demolishing="+demolishing);
        }
        System.out.println("OK player build turns build="+Version.buildString()+" ticks=540 active="+active+" breaking="+demolishing+" pairs=1152 complete="+completed+" split="+split);
    }
}
