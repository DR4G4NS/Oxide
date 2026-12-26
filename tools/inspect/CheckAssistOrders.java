import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.*;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Replay a leader and a builder, or a moving player and the builder
 * following that player. Check each frame up to and after completion. */
public final class CheckAssistOrders {
    static int tick, ticks, finishes, payments, errors;
    static String label, mismatch;
    static java.lang.reflect.Field fraction, total, left;
    static java.lang.reflect.Field field(String name)throws Exception{
        var f=ConstructBuild.class.getDeclaredField(name);
        f.setAccessible(true);
        return f;
    }
    static void check(DataInputStream in,String field,float expected)throws IOException{
        float actual=in.readFloat();
        if(actual!=expected&&mismatch==null)mismatch=label+" t="+tick+" "+field+" Oxide="+actual+" JAR="+expected;
    }
    static void run(DataInputStream in,int kind,int mode)throws Exception{
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=false;
        Vars.indexer=new BlockIndexer();
        for(int j=0;j<144;j++)for(int i=0;i<144;i++)
            Vars.world.tiles.set(i,j,new Tile(i,j,33,0,0));
        var start=Vars.world.tile(20,20);
        start.setBlock(Blocks.coreShard,Team.sharded,0);
        var core=(CoreBuild)start.build;
        Vars.indexer.addIndex(start);
        Vars.state.teams.registerCore(core);
        core.items.set(Items.copper,500);
        var tile=Vars.world.tile(84,59);
        var wall=Blocks.copperWallLarge;
        var plans=Team.sharded.data().plans;
        boolean player=mode==2;
        if(!player)plans.addLast(new Teams.BlockPlan(tile.x,tile.y,(short)0,wall,null));
        var leader=(player?UnitTypes.alpha:UnitTypes.poly).create(Team.sharded);
        leader.id=in.readInt();
        leader.set(580f,510f);
        leader.rotation=50f;
        leader.add();
        leader.updateLastPosition();
        Player actor=null;
        if(player){
            actor=Player.create();
            actor.team(Team.sharded);
            actor.unit(leader);
            actor.set(leader.x,leader.y);
            actor.add();
        }else leader.command().command(UnitCommand.rebuildCommand);
        var u=Vars.content.unit(kind).create(Team.sharded);
        u.set(mode==1?597f:395f,412f);
        u.rotation=137f;
        u.id=in.readInt();
        label=u.type.name+" #"+mode;
        u.add();
        u.updateLastPosition();
        u.command().command(UnitCommand.assistCommand);
        if(mode==1)u.command().setStance(UnitStance.holdPosition);
        int lastStock=core.items.get(Items.copper);
        mismatch=null;
        for(int t=1;t<=480;t++){
            Time.delta=1f;Time.update();
            Time.time=1000f+t;
            if(player){
                float x=580f+Math.min(t,300)*0.5f,y=510f+Math.min(t,360)*0.625f;
                actor.set(x,y);
                leader.set(x,y);
            }
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            if(t==1)arc.math.Mathf.rand.setSeed(1111);
            if(!player)leader.update();
            if(t==1)arc.math.Mathf.rand.setSeed(1111);
            u.update();
            tick=t;
            ticks++;
            check(in,"x",u.x);check(in,"y",u.y);
            check(in,"vx",u.vel.x);check(in,"vy",u.vel.y);
            check(in,"rotation",u.rotation);
            check(in,"elevation",u.elevation);
            check(in,"plan",u.buildPlan()==null?-1:u.buildPlan().tile().pos());
            check(in,"block",tile.block().id);
            int stock=core.items.get(Items.copper);
            check(in,"copper",stock);
            if(stock<lastStock)payments+=lastStock-stock;
            lastStock=stock;
            var b=tile.build instanceof ConstructBuild c?c:null;
            check(in,"progress",b==null?0:b.progress);
            check(in,"fraction",b==null?0:((float[])fraction.get(b))[0]);
            check(in,"total",b==null?0:((float[])total.get(b))[0]);
            check(in,"left",b==null?0:((int[])left.get(b))[0]);
        }
        if(mismatch!=null){
            errors++;
            System.err.println(mismatch);
        }
        if(tile.block()==wall)finishes++;
        if(actor!=null)actor.remove();
        if(leader.isAdded())leader.remove();
        u.remove();core.remove();if(tile.build!=null)tile.build.remove();
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(144,144);
        Vars.collisions=new EntityCollisions();
        Vars.fogControl=new FogControl();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-250,-250,1700,1700);
        fraction=field("accumulator");
        total=field("totalAccumulator");
        left=field("itemsLeft");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"assist-orders.bin"))))){
            for(int kind:new int[]{5,6,7,8,21,22,23,24,35,36,37})
                for(int mode=0;mode<3;mode++)run(in,kind,mode);
            if(in.read()!=-1)throw new AssertionError("trailing assist data");
        }
        if(errors>0)throw new AssertionError("assist routes with errors "+errors);
        System.out.println("OK assist orders build="+Version.buildString()+" ticks="+ticks+" finishes="+finishes+" copper="+payments);
    }
}
