import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.entities.units.BuildPlan;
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
            int stock=sample(in,u,tile,core);
            if(stock<lastStock)payments+=lastStock-stock;
            lastStock=stock;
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
    static int sample(DataInputStream in, Unit u, Tile tile, CoreBuild core)throws Exception{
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
        check(in,"fraction",b==null?0:((float[])CheckBuilderOrders.fraction.get(b))[0]);
        check(in,"total",b==null?0:((float[])CheckBuilderOrders.total.get(b))[0]);
        check(in,"left",b==null?0:((int[])CheckBuilderOrders.left.get(b))[0]);
        return stock;
    }
    /** A pilot contributes one turn. An autonomous tower does the
     * remaining work. Read the actor from the retired ConstructBuild. */
    static void tower(Path dir)throws Exception{
        int samples=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("tower-helper.bin"))))){
            samples+=towerTrial(in,1f,1f);
            samples+=towerTrial(in,0f,1f);
            samples+=towerTrial(in,1f,0f);
            if(in.read()!=-1)throw new AssertionError("trailing tower helper data");
        }
        if(samples!=307)throw new AssertionError("tower work duration "+samples);
        System.out.println("Tower helper samples="+samples+" finishes=6");
    }

    static int towerTrial(DataInputStream in,float rate,float local)throws Exception{
        Time.clear();
        Time.time=0;
        Time.delta=1;
        var team=Team.sharded;
        var core=CheckBuildLeaders.arena(team);
        var tile=Vars.world.tile(44,56);
        var base=Vars.world.tile(64,64);
        base.setBlock(Blocks.buildTower,team,0);
        var tower=(mindustry.world.blocks.defense.BuildTurret.BuildTurretBuild)base.build;
        var lead=UnitTypes.alpha.create(team);
        int samples=0;
        lead.id=in.readInt();
        lead.set(480f,445f);
        lead.add();
        var player=Player.create();
        player.team(team);
        player.unit(lead);
        player.add();
        for(boolean breaking:new boolean[]{false,true}){
            label="tower helper rate="+rate+" team="+local+" breaking="+breaking;
            mismatch=null;
            lead.addBuild(breaking?new BuildPlan(tile.x,tile.y):new BuildPlan(tile.x,tile.y,0,Blocks.copperWallLarge));
            team.rules().buildSpeedMultiplier=local;
            Vars.state.rules.buildSpeedMultiplier=rate;
            lead.updateBuildLogic();
            Vars.state.rules.buildSpeedMultiplier=1f;
            team.rules().buildSpeedMultiplier=1f;
            if(!(tile.build instanceof ConstructBuild site))throw new AssertionError(label+" could not start");
            tick=0;
            check(in,"initial block",tile.blockID());
            check(in,"initial progress",site.progress);
            check(in,"initial copper",core.items.get(Items.copper));
            if(site.lastBuilder!=lead)throw new AssertionError(label+" pilot");
            int count=in.readUnsignedShort();
            if(count<2||count>120)throw new AssertionError(label+" duration "+count);
            for(tick=1;tick<=count;tick++){
                Time.time+=1f;
                Vars.state.teams.updateTeamStats();
                tower.power.status=1f;
                tower.liquids.set(Liquids.nitrogen,10f);
                tower.updateConsumption();
                tower.updateTile();
                check(in,"block",tile.blockID());
                check(in,"progress",tile.build==site?site.progress:0f);
                check(in,"copper",core.items.get(Items.copper));
                samples++;
            }
            byte[] actual=CheckBuildTower.data(in);
            byte[] expected=CheckBuildLeaders.finish(site,tile);
            if(mismatch!=null){
                errors++;
                System.err.println(mismatch);
            }
            if(site.lastBuilder!=lead||!java.util.Arrays.equals(expected,actual)){
                errors++;
                System.err.println(label+" finish Oxide="+java.util.HexFormat.of().formatHex(actual)+
                    " JAR="+java.util.HexFormat.of().formatHex(expected));
            }
            lead.clearBuilding();
            tower.updateConsumption();
            tower.updateTile();
        }
        player.remove();
        return samples;
    }
    public static void main(String[] args)throws Exception{
        CheckBuilderOrders.setup();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"assist-orders.bin"))))){
            for(int kind:new int[]{5,6,7,8,21,22,23,24,35,36,37})
                for(int mode=0;mode<3;mode++)run(in,kind,mode);
            if(in.read()!=-1)throw new AssertionError("trailing assist data");
        }
        CheckBuildLeaders.checkAll(Path.of(args[0]));
        tower(Path.of(args[0]));
        if(errors>0)throw new AssertionError("assist routes with errors "+errors);
        System.out.println("OK assist orders build="+Version.buildString()+" ticks="+ticks+" finishes="+finishes+" copper="+payments);
    }
}
