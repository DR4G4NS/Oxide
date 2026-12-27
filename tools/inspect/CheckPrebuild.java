import arc.Events;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.*;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** World load and a live prebuild controller, including delayed item pickups. */
public final class CheckPrebuild {
    static int ticks, finishes, stored, errors;

    static void add(int x,int y,int block){
        Team.crux.data().plans.addFirst(new Teams.BlockPlan((short)x,(short)y,(short)0,Vars.content.block(block),null));
    }

    static void run(DataInputStream in,int kind,int mode)throws Exception{
        Time.clear();
        Time.time=0;
        Groups.clear();
        Vars.state=new GameState();
        var rules=Vars.state.rules;
        rules.unitCap=1000;
        rules.waves=mode==7;
        rules.waveTimer=false;
        rules.attackMode=true;
        rules.enemyCoreBuildRadius=0;
        rules.infiniteResources=mode==6;
        var team=Team.crux;
        team.rules().prebuildAi=true;
        boolean wall=kind>=58;
        rules.planet=mode==0?Planets.sun:(wall!=(mode==9)?Planets.erekir:Planets.serpulo);
        var item=wall?Items.beryllium:Items.copper;
        var block=wall?Blocks.berylliumWallLarge:Blocks.copperWallLarge;
        boolean ore=mode==2||mode==3||mode==5;
        int ox=mode==2?36:87,oy=mode==2?26:65;
        Vars.world.beginMapLoad();
        for(int j=0;j<144;j++)for(int i=0;i<144;i++){
            boolean mine=ore&&i==ox&&j==oy;
            int overlay=mine?(wall?177:167):(mode==0&&i==87&&j==65?167:0);
            Vars.world.tiles.set(i,j,new Tile(i,j,33,overlay,mine&&wall?80:0));
        }
        var start=Vars.world.tile(20,20);
        start.setBlock(Blocks.coreShard,team,0);
        var core=(CoreBuild)start.build;
        Vars.state.teams.registerCore(core);
        add(72,59,block.id);
        if(mode==0){
            add(22,21,257);add(17,19,261);add(23,25,181);
            add(87,65,325);add(23,21,257);add(19,22,287);
        }
        Vars.world.setGenerating(false);
        Events.fire(new EventType.WorldLoadEvent());
        Groups.resize(-250,-250,1700,1700);
        core.storageCapacity=core.block.itemCapacity;
        for(var resource:Vars.content.items())core.items.set(resource,500);
        core.items.set(item,switch(mode){case 2,3,4,6,8->0;case 5->5;default->500;});
        var plans=team.data().plans;
        if(in.readInt()!=plans.size)throw new AssertionError("prebuild plan count");
        for(var plan:plans){
            if(in.readInt()!=((plan.x<<16)|plan.y))throw new AssertionError("prebuild load order");
        }
        var u=Vars.content.unit(kind).create(team);
        u.set(480f,445f);
        u.rotation=137f;
        u.id=in.readInt();
        u.add();
        u.updateLastPosition();
        CheckBuilderOrders.label=u.type.name+" #"+mode;
        CheckBuilderOrders.mismatch=null;
        var tile=Vars.world.tile(72,59);
        float clock=0;
        int steps=in.readInt();
        for(int t=1;t<=steps;t++){
            Time.delta=in.readFloat();
            clock+=Time.delta;
            Time.update();
            Time.time=clock;
            if(t==181&&mode==8)core.items.set(item,500);
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            u.update();
            CheckBuilderOrders.tick=t;
            ticks++;
            CheckBuilderOrders.check(in,"x",u.x);
            CheckBuilderOrders.check(in,"y",u.y);
            CheckBuilderOrders.check(in,"vx",u.vel.x);
            CheckBuilderOrders.check(in,"vy",u.vel.y);
            CheckBuilderOrders.check(in,"rotation",u.rotation);
            CheckBuilderOrders.check(in,"elevation",u.elevation);
            CheckBuilderOrders.check(in,"plan",u.buildPlan()==null?-1:u.buildPlan().tile().pos());
            CheckBuilderOrders.check(in,"block",tile.block().id);
            CheckBuilderOrders.check(in,"progress",tile.build instanceof ConstructBuild c?c.progress:0f);
            CheckBuilderOrders.check(in,"stock",core.items.get(item));
            CheckBuilderOrders.check(in,"held",u.stack.item==item?u.stack.amount:0);
            CheckBuilderOrders.check(in,"beam",u.mineTile==null?-1:u.mineTile.pos());
            CheckBuilderOrders.check(in,"timer",u.mineTimer);
            CheckBuilderOrders.check(in,"update",u.updateBuilding?1:0);
            CheckBuilderOrders.check(in,"plans",plans.size);
        }
        if(CheckBuilderOrders.mismatch!=null){
            errors++;
            System.err.println(CheckBuilderOrders.mismatch);
        }
        if(tile.block()==block)finishes++;
        stored+=core.items.get(item);
    }

    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        Vars.spawner=new mindustry.ai.WaveSpawner();
        Vars.logic=new Logic();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"prebuild.bin"))))){
            for(int kind:new int[]{35,36,37,58,59,60})
                for(int mode=0;mode<10;mode++)run(in,kind,mode);
            if(in.read()!=-1)throw new AssertionError("trailing prebuild data");
        }
        if(errors>0)throw new AssertionError("prebuild scenarios with errors "+errors);
        System.out.println("OK prebuild build="+Version.buildString()+" ticks="+ticks+" finishes="+finishes+" stored="+stored);
    }
}
