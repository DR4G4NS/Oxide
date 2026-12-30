import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.content.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;

/** Follow the unit's buildCounter through LogicAI takeover and release.
 * Compare the real construction and material charge on the same turns. */
final class CheckWorkCredit {
    static int locked, capped, work, partial, stranded, errors;
    static final float[] deltas={0.25f,0.5f,1.5f,0.875f,2f,0.5f};

    static void run(DataInputStream in)throws Exception{
        int kind=in.readShort();
        var team=Team.get(in.readUnsignedByte());
        int mode=in.readUnsignedByte();
        Time.clear();
        Time.time=0;
        var core=CheckBuildLeaders.arena(team);
        if(kind>=30&&kind<=34&&mode!=14&&mode!=15){
            for(int y=46;y<=66;y++)for(int x=51;x<=68;x++)
                Vars.world.tiles.set(x,y,new mindustry.world.Tile(x,y,Blocks.water.id,0,0));
        }
        var rules=Vars.state.rules;
        rules.logicUnitControl=rules.logicUnitBuild=rules.logicUnitDeconstruct=true;
        var processor=Vars.world.tile(35,45);
        processor.setBlock(Blocks.microProcessor,team,0);
        var tile=Vars.world.tile(72,59);
        boolean remove=mode==3||mode==5;
        if(remove)tile.setBlock(Blocks.copperWallLarge,team,0);
        var u=Vars.content.unit(kind).create(team);
        u.id=in.readInt();
        u.set(480,445);
        u.rotation=137f;
        u.add();
        u.updateLastPosition();
        var counter=CheckPlayerQueue.buildCounter(u);
        var exec=new LExecutor();
        exec.team=team;
        exec.unit=CheckLogicBuilders.object(u);
        exec.thisv=CheckLogicBuilders.object(processor.build);
        var player=Player.create();
        player.team(team);
        if(mode==12||mode==13){
            u.command().command(mindustry.ai.UnitCommand.repairCommand);
            u.addBuild(new mindustry.entities.units.BuildPlan(72,59,0,Blocks.copperWallLarge));
            if(mode==13)u.command().command(mindustry.ai.UnitCommand.repairCommand);
        }
        boolean mismatch=false;
        for(int t=1;t<=36;t++){
            Time.delta=deltas[(t-1)%deltas.length];
            Time.update();
            if(t==1&&(mode==1||mode==4||mode==5||mode==7||mode==15))
                CheckLogicBuilders.issue(exec,LUnitControl.stop,0,0,null,CheckLogicBuilders.number(0));
            if(mode==1&&t==16||(mode==2||mode==3)&&t==11||mode==4&&t==4)
                CheckLogicBuilders.issue(exec,LUnitControl.unbind,0,0,null,CheckLogicBuilders.number(0));
            if(t==17&&(mode==6||mode==7)||t==1&&(mode>=8&&mode<=11||mode>=16)){
                if(mode>=16)player.add();
                player.unit(u);
                u.clearBuilding();
                if(mode!=8&&mode!=10)
                    u.addBuild(new mindustry.entities.units.BuildPlan(72,59,0,Blocks.copperWallLarge));
                u.updateBuilding=mode!=9&&mode!=17;
            }
            if(t==7&&mode>=16){
                player.remove();
                if(u.isPlayer())throw new AssertionError("pilot still present");
            }
            if(t==17&&mode==8||t==7&&mode>=9&&mode<=11){
                player.unit(null);
                if(mode==9&&u.isCommandable())u.command().command(mindustry.ai.UnitCommand.rebuildCommand);
            }
            if(t==1&&(mode==2||mode==3)||t==4&&mode==4||t==17&&(mode<=3||mode==5||mode==8||mode==10||mode==11)){
                if(remove)CheckLogicBuilders.issue(exec,LUnitControl.deconstruct,72,59,null,CheckLogicBuilders.number(0));
                else CheckLogicBuilders.issue(exec,LUnitControl.build,72.49,59.5,Blocks.copperWallLarge,CheckLogicBuilders.number(0));
            }
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            if(u.isPlayer())u.updateBuildLogic();
            else u.update();
            if(mode==14||mode==15){
                if(u.isValid()||u.isAdded()||tile.build!=null)
                    throw new AssertionError("stranded "+u.type.name+" "+team+" mode="+mode);
                stranded++;
                break;
            }
            if(!u.isValid())throw new AssertionError("lost worker "+u.type.name+" at turn "+t);
            boolean logic=u.controller() instanceof LogicAI;
            int goal=u.buildPlan()==null?-1:u.buildPlan().tile().pos();
            float credit=counter.getFloat(u);
            float progress=tile.build instanceof ConstructBuild b?b.progress:0f;
            int copper=core.items.get(Items.copper);
            boolean controlled=in.readBoolean(), updating=in.readBoolean();
            int plan=in.readInt();
            float value=in.readFloat();
            int block=in.readShort();
            float p=in.readFloat();
            int stock=in.readInt();
            if(logic)locked++;
            if(credit==10f)capped++;
            if(credit%1f!=0f)partial++;
            if(progress>0f&&progress<1f)work++;
            if(!mismatch&&(controlled!=logic||updating!=u.updateBuilding||plan!=goal||
                credit!=value||block!=tile.blockID()||progress!=p||stock!=copper)){
                mismatch=true;
                if(errors++<14)System.err.println("credit "+u.type.name+" team="+team+" mode="+mode+
                    " t="+t+" logic="+controlled+"/"+logic+" updating="+updating+"/"+u.updateBuilding+
                    " order="+plan+"/"+goal+" credit="+value+"/"+credit+" block="+block+"/"+tile.blockID()+
                    " progress="+p+"/"+progress+" stock="+stock+"/"+copper);
            }
        }
        u.remove();
        core.remove();
        processor.build.remove();
        if(tile.build!=null)tile.build.remove();
    }

    // Companion of paused_rebuild_command_reactivates_the_worker_after_one_turn.
    static void pausedRebuild(){
        Time.clear();
        var team=Team.sharded;
        var core=CheckBuildLeaders.arena(team);
        var tile=Vars.world.tile(72,59);
        team.data().plans.addLast(new mindustry.game.Teams.BlockPlan(
            tile.x,tile.y,(short)0,Blocks.copperWall,null));
        var worker=UnitTypes.poly.create(team);
        worker.set(480,445);
        worker.add();
        worker.updateLastPosition();
        worker.command().command(mindustry.ai.UnitCommand.rebuildCommand);
        worker.updateBuilding=false;
        for(int t=1;t<=10;t++){
            Time.delta=1f;
            Time.update();
            Time.time=1000f+t;
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            worker.update();
            if(!worker.updateBuilding || t==1 && tile.build!=null)
                throw new AssertionError("rebuild activation at "+t);
        }
        if(!(tile.build instanceof ConstructBuild b)||b.progress!=0.2f)
            throw new AssertionError("paused rebuild progress "+tile.build);
        worker.remove();
        tile.build.remove();
        core.remove();
    }

    // Rebuild and assist controllers draw separate initial intervals.
    static void staggered(int seed,int copied,float total){
        Time.clear();
        var team=Team.sharded;
        var core=CheckBuildLeaders.arena(team);
        var tile=Vars.world.tile(72,59);
        team.data().plans.addLast(new mindustry.game.Teams.BlockPlan(
            tile.x,tile.y,(short)0,Blocks.copperWall,null));
        var leader=UnitTypes.poly.create(team);
        var helper=UnitTypes.poly.create(team);
        for(var worker:new Unit[]{leader,helper}){
            worker.set(480,445);
            worker.add();
            worker.updateLastPosition();
        }
        leader.command().command(mindustry.ai.UnitCommand.rebuildCommand);
        helper.command().command(mindustry.ai.UnitCommand.assistCommand);
        float previous=0;
        for(int t=1;t<=copied+1;t++){
            Time.delta=1f;
            Time.update();
            Time.time=1000f+t;
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            if(t==1)arc.math.Mathf.rand.setSeed(seed);
            leader.update();
            helper.update();
            if((helper.buildPlan()!=null)!=(t>=copied))
                throw new AssertionError("copy time seed="+seed+" t="+t);
            float progress=tile.build instanceof ConstructBuild b?b.progress:0;
            if(t==copied+1&&!(Math.abs((progress-previous)*Blocks.copperWall.buildTime-total)<0.001))
                throw new AssertionError("combined work seed="+seed+" t="+t);
            previous=progress;
        }
        leader.remove();
        helper.remove();
        tile.build.remove();
        core.remove();
    }

    static void check(Path folder)throws Exception{
        staggered(1111,22,4.4f);
        staggered(21,17,4.4f);
        staggered(45,10,4.4f);
        staggered(3030,5,2.8f);
        pausedRebuild();
        int n=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(folder.resolve("build-credit.bin"))))){
            while(in.available()>0){run(in);n++;}
        }
        n-=stranded;
        System.out.println("Builder credit cases="+n+" ticks="+n*36+" controlled="+locked+" cap="+capped+
            " fractional="+partial+" active="+work+" stranded="+stranded+" errors="+errors);
        if(errors!=0||n!=382||stranded!=20||locked!=8550||capped!=2072||partial!=9868||work!=8504)
            throw new AssertionError("builder time");
    }
}
