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

/** Drive the official builder over an independent map, including resource
 * starvation, unlimited resources, a held position and idle retreat. */
public final class CheckBuilderOrders {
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
    static int sample(DataInputStream in,CoreBuild core,Unit u,Tile tile)throws Exception{
        check(in,"x",u.x);check(in,"y",u.y);
        check(in,"vx",u.vel.x);check(in,"vy",u.vel.y);
        check(in,"rotation",u.rotation);
        check(in,"elevation",u.elevation);
        check(in,"plan",u.buildPlan()==null?-1:u.buildPlan().tile().pos());
        check(in,"block",tile.block().id);
        int stock=core.items.get(Items.copper);
        check(in,"copper",stock);
        var b=tile.build instanceof ConstructBuild c?c:null;
        check(in,"progress",b==null?0:b.progress);
        check(in,"fraction",b==null?0:((float[])fraction.get(b))[0]);
        check(in,"total",b==null?0:((float[])total.get(b))[0]);
        check(in,"left",b==null?0:((int[])left.get(b))[0]);
        return stock;
    }
    static CoreBuild arena(int mode){
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=false;
        Vars.state.rules.infiniteResources=mode==5;
        if(mode==3) {
            Vars.state.rules.buildCostMultiplier=1.25f;
            Vars.state.rules.buildSpeedMultiplier=0.75f;
            Team.sharded.rules().buildSpeedMultiplier=2f;
        }
        Vars.indexer=new BlockIndexer();
        for(int j=0;j<144;j++)for(int i=0;i<144;i++)
            Vars.world.tiles.set(i,j,new Tile(i,j,33,0,0));
        var start=Vars.world.tile(20,20);
        start.setBlock(Blocks.coreShard,Team.sharded,0);
        var core=(CoreBuild)start.build;
        Vars.indexer.addIndex(start);
        Vars.state.teams.registerCore(core);
        core.items.set(Items.copper,mode==2?5:500);
        return core;
    }
    static void run(DataInputStream in,int kind,int mode)throws Exception{
        var core = arena(mode);
        var u=Vars.content.unit(kind).create(Team.sharded);
        u.set(480f,445f);
        u.rotation=137f;
        u.id=in.readInt();
        label=u.type.name+" #"+mode;
        u.add();
        u.updateLastPosition();
        var ai=u.command();
        ai.command(UnitCommand.rebuildCommand);
        if(mode==1)ai.setStance(UnitStance.holdPosition);
        var tile=Vars.world.tile(mode==0?112:72,59);
        var wall=Blocks.copperWallLarge;
        var plans=Team.sharded.data().plans;
        if(mode!=4)plans.addLast(new Teams.BlockPlan(tile.x,tile.y,(short)0,wall,null));
        var threat=UnitTypes.dagger.create(Team.crux);
        if(mode==4){
            threat.set(770f,445f);
            threat.add();
        }
        if(!Build.validPlace(wall,Team.sharded,tile.x,tile.y,0))throw new AssertionError(label+" illegal test placement");
        int lastStock=core.items.get(Items.copper);
        mismatch=null;
        for(int t=1;t<=720;t++){
            Time.delta=1f;Time.update();
            Time.time=1000f+t;
            if(t==193&&mode==2)core.items.set(Items.copper,500);
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            if(t==1)arc.math.Mathf.rand.setSeed(1111);
            u.update();
            tick=t;
            ticks++;
            int stock=sample(in,core,u,tile);
            if(stock<lastStock)payments+=lastStock-stock;
            lastStock=stock;
        }
        if(mismatch!=null){
            errors++;
            System.err.println(mismatch);
        }
        if(tile.block()==wall)finishes++;
        if(threat.isAdded())threat.remove();
        u.remove();core.remove();if(tile.build!=null)tile.build.remove();
    }
    static void setup()throws Exception{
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
    }
    public static void main(String[] args)throws Exception{
        setup();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"builder-orders.bin"))))){
            for(int kind:new int[]{5,6,7,8,21,22,23,24,35,36,37})
                for(int mode=0;mode<6;mode++)run(in,kind,mode);
            if(in.read()!=-1)throw new AssertionError("trailing builder data");
        }
        if(errors>0)throw new AssertionError("builder routes with errors "+errors);
        CheckWorkerLift.compare(Path.of(args[0]), "builder");
        System.out.println("OK builder orders build="+Version.buildString()+" ticks="+ticks+" finishes="+finishes+" copper="+payments);
    }
}
