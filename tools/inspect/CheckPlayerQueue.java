import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.entities.units.BuildPlan;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.*;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Replay a player's ordered requests directly through the official unit. */
public final class CheckPlayerQueue {
    static java.lang.reflect.Field buildCounter(mindustry.gen.Unit body) throws NoSuchFieldException {
        java.lang.reflect.Field field=null;
        for(Class<?> type=body.getClass();type!=null;type=type.getSuperclass()){
            try{field=type.getDeclaredField("buildCounter");break;}
            catch(NoSuchFieldException e){/* Inherited by a specialized unit class. */}
        }
        if(field==null)throw new NoSuchFieldException("buildCounter "+body.type.name);
        field.setAccessible(true);
        return field;
    }

    static final int[][] sites={{80,61,217},{56,60,216},{65,63,218},{59,63,-1},
        {66,57,257},{57,67,220},{71,64,216},{52,61,216}};
    static int cases,ticks,done,t;
    static String error;
    static Map<String,Integer> failures=new LinkedHashMap<>();
    static void check(String field,float expected,float actual){
        if(error==null && expected!=actual)error="tick="+t+" "+field+" JAR="+expected+" Oxide="+actual;
    }
    static void receive(Unit body,int mode){
        body.clearBuilding();
        body.updateBuilding=!(mode==9 && t>=30 && t<100);
        if(mode==17&&t==30)return;
        int start=mode==12?4:mode==13?3:0;
        for(int i=0;i<sites.length;i++){
            int[] row=sites[(i+start)%sites.length];
            int x=row[0],y=row[1],id=row[2];
            Tile tile=Vars.world.tile(x,y);
            if(id==-1){
                if(tile.block()!=Blocks.air)body.plans.addLast(new BuildPlan(x,y));
            }else{
                Block block=Vars.content.block(id);
                int rotation=id==257?2:0;
                if(tile.block()==block && tile.team()!=Team.derelict && (!block.rotate || tile.build!=null && tile.build.rotation==rotation))continue;
                body.plans.addLast(new BuildPlan(x,y,rotation,block));
            }
        }
    }
    static void run(DataInputStream in)throws Exception{
        int kind=in.readShort(),mode=in.readUnsignedByte();
        error=null;
        Groups.clear();Time.clear();
        Vars.state=new GameState();
        Vars.state.set(GameState.State.playing);
        var r=Vars.state.rules;
        r.waves=false;r.enemyCoreBuildRadius=0;
        r.infiniteResources=mode==1||mode==2;
        r.instantBuild=mode==2;
        r.buildSpeedMultiplier=mode==18?20:4;
        r.derelictRepair=true;
        Team team=Team.sharded;
        team.rules().infiniteResources=mode==3;
        Vars.indexer=new BlockIndexer();
        for(int j=0;j<144;j++)for(int i=0;i<144;i++)Vars.world.tiles.set(i,j,new Tile(i,j,33,0,0));
        var tile=Vars.world.tile(20,20);
        int coreId=kind==37?341:339;
        tile.setBlock(Vars.content.block(coreId),team,0);
        var core=(CoreBuild)tile.build;
        Vars.state.teams.registerCore(core);
        Vars.indexer.addIndex(tile);
        core.storageCapacity=core.block.itemCapacity;
        for(var item:Vars.content.items())core.items.set(item,500);
        if(mode==14){
            tile.setAir();
            if(team.core()!=null)throw new AssertionError("unexpected core");
        }
        if(mode==4||mode==5||mode==18)core.items.set(Items.copper,mode==4?0:mode==5?5:14);
        if(mode==5){core.items.set(Vars.content.item(2),0);core.items.set(Vars.content.item(10),0);}
        Vars.world.tile(59,63).setBlock(Blocks.copperWall,team,0);
        Vars.world.tile(52,61).setBlock(Blocks.copperWall,team,0);
        if(mode==11)Vars.world.tile(80,61).setBlock(Vars.content.block(219),Team.crux,0);
        if(mode==12)Vars.world.tile(66,57).setBlock(Blocks.conveyor,team,0);
        if(mode==16)Vars.world.tile(80,61).setBlock(Blocks.copperWallLarge,Team.derelict,0);
        var body=Vars.content.unit(kind).create(team);
        body.set(mode==6?384f:520f,480f);
        body.add();
        var field=buildCounter(body);
        var blocker=UnitTypes.dagger.create(Team.crux);
        if(mode==8){blocker.set(644f,492f);blocker.add();}
        Vars.state.teams.updateTeamStats();
        for(t=1;t<=300;t++){
            Time.update();Time.time=t;
            Time.delta=mode==10?new float[]{.25f,.25f,.5f,1.5f,2.75f,16}[(t-1)%6]:1f;
            if((t==41&&mode==7)||(t==125&&(mode==6||mode==7)))body.x=t==41?170:520;
            if(t==85&&mode==8)blocker.remove();
            if(t==101&&(mode==4||mode==5||mode==18))for(var item:Vars.content.items())core.items.set(item,500);
            if(t==40&&mode==19)core.items.set(Items.copper,0);
            if(t==190&&mode==19)core.items.set(Items.copper,500);
            if(t==1 || mode==9 && (t==30||t==100) || mode==15 && t%11==0 || mode==17 && (t==30||t==125))receive(body,mode);
            Groups.unit.updatePhysics();
            body.updateBuildLogic();
            check("credit",field.getFloat(body),in.readFloat());
            var encoded=new DataInputStream(new ByteArrayInputStream(in.readNBytes(in.readUnsignedShort())));
            var plans=mindustry.io.TypeIO.readPlansQueueNet(arc.util.io.Reads.get(encoded));
            check("remaining",0,encoded.available());
            check("length",body.plans.size,plans.size);
            for(int i=0;i<Math.min(plans.size,body.plans.size);i++){
                var actual=plans.get(i);
                var expected=body.plans.get(i);
                check("plan"+i,expected.tile().pos(),actual.tile().pos());
                check("action"+i,expected.breaking?1:0,actual.breaking?1:0);
                if(!expected.breaking&&!actual.breaking){
                    check("block"+i,expected.block.id,actual.block.id);
                    check("direction"+i,expected.rotation,actual.rotation);
                    if(actual.config!=null)throw new AssertionError("unexpected plan config");
                }
            }
            for(int[] row:sites){
                var b=Vars.world.tile(row[0],row[1]);
                check("block"+row[0],b.block().id,in.readShort());
                check("progress"+row[0],b.build instanceof ConstructBuild cb?cb.progress:0,in.readFloat());
                check("team"+row[0],b.team().id,in.readUnsignedByte());
                check("rotation"+row[0],b.block()==Blocks.conveyor?b.build.rotation:0,in.readUnsignedByte());
            }
            for(int id:new int[]{0,2,10})check("stock"+id,core.items.get(Vars.content.item(id)),in.readInt());
            ticks++;
        }
        if(error!=null){
            String label="mode "+mode+" "+error.split(" ")[1];
            if(!failures.containsKey(label))System.err.println(body.type.name+" "+mode+" "+error);
            failures.merge(label,1,Integer::sum);
        }
        if(body.plans.size==0)done++;
        cases++;
    }
    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"player-queues.bin"))))){
            while(in.available()>0)run(in);
        }
        String summary="player queues build="+Version.buildString()+" cases="+cases+" ticks="+ticks+" completed="+done;
        if(!failures.isEmpty())throw new AssertionError(summary+" "+failures);
        System.out.println("OK "+summary);
    }
}
