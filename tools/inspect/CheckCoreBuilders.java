import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.ai.types.*;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.*;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Core-team builders have different targeting and fallback rules from
 * units following a player-issued rebuild command. */
public final class CheckCoreBuilders {
    static int ticks, finishes, errors;
    static void run(DataInputStream in,int kind,int mode)throws Exception{
        Time.time=0;
        Vars.state=new GameState();
        var rules=Vars.state.rules;
        rules.unitCap=1000;
        rules.waves=mode==5;
        rules.waveTimer=false;
        rules.attackMode=true;
        rules.enemyCoreBuildRadius=0;
        rules.infiniteResources=mode==8;
        var team=Team.crux;
        team.rules().rtsAi=mode==5;
        team.rules().buildAi=mode!=1;
        Vars.indexer=new BlockIndexer();
        for(int j=0;j<144;j++)for(int i=0;i<144;i++)
            Vars.world.tiles.set(i,j,new Tile(i,j,33,0,0));
        var start=Vars.world.tile(20,20);
        start.setBlock(Blocks.coreShard,team,0);
        var core=(CoreBuild)start.build;
        Vars.indexer.addIndex(start);
        Vars.state.teams.registerCore(core);
        core.items.set(Items.copper,mode==2?5:500);
        Mathf.rand.setSeed(92100+kind*10+mode);
        var u=Vars.content.unit(kind).create(team);
        u.set(480f,445f);
        u.rotation=137f;
        u.id=in.readInt();
        u.add();
        u.updateLastPosition();
        if(!(u.controller() instanceof BuilderAI))throw new AssertionError("wrong controller");
        for(var m:u.mounts)m.reload=1000000f;
        CheckBuilderOrders.label=u.type.name+" #"+mode;
        CheckBuilderOrders.mismatch=null;
        var tile=Vars.world.tile(mode==0||mode==4||mode==7?112:72,59);
        var wall=Blocks.copperWallLarge;
        if(mode!=3&&mode!=6)team.data().plans.addLast(new Teams.BlockPlan(tile.x,tile.y,(short)0,wall,null));
        var turret=Vars.world.tile(90,62);
        if(mode==4){
            turret.setBlock(Blocks.duo,Team.sharded,0);
            Vars.indexer.addIndex(turret);
        }
        Unit threat=null;
        for(int t=1;t<=720;t++){
            Time.delta=1f;Time.update();Time.time=t;
            if(t==193&&mode==2)core.items.set(Items.copper,500);
            if(t==1&&(mode==3||mode==6)||t==41&&mode==7){
                threat=UnitTypes.dagger.create(Team.sharded);
                threat.set(mode==6?540f:770f,445f);
                threat.add();
            }
            if(t==191&&mode==7)threat.remove();
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            u.update();
            CheckBuilderOrders.tick=t;
            ticks++;
            CheckBuilderOrders.sample(in,core,u,tile);
        }
        if(CheckBuilderOrders.mismatch!=null){
            errors++;
            System.err.println(CheckBuilderOrders.mismatch);
        }
        if(tile.block()==wall)finishes++;
        if(threat!=null&&threat.isAdded())threat.remove();
        u.remove();core.remove();
        if(tile.build!=null)tile.build.remove();
        if(turret.build!=null)turret.build.remove();
    }
    public static void main(String[] args)throws Exception{
        CheckBuilderOrders.setup();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"core-orders.bin"))))){
            for(int kind:new int[]{35,36,37,58,59,60})
                for(int mode=0;mode<9;mode++)run(in,kind,mode);
            if(in.read()!=-1)throw new AssertionError("trailing core builder data");
        }
        if(errors>0)throw new AssertionError("core builder scenarios with errors "+errors);
        System.out.println("OK core builders build="+Version.buildString()+" ticks="+ticks+" finishes="+finishes);
    }
}
