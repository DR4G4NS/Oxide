import arc.math.geom.Vec2;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.types.CommandAI;
import mindustry.ai.types.FlyingFollowAI;
import mindustry.entities.units.AIController;
import mindustry.core.Version;
import mindustry.entities.EntityCollisions;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.input.InputHandler;

/** Exercise saved and newly submitted orders during a native descent.
 * Compare the controller and network-visible body on every tick. */
public final class CheckFallingOrders {
    static int cases,ticks,attacks,queued,missiles,tracking,leaders;
    static java.lang.reflect.Field target,fallback;
    static void locks(DataInputStream in, Unit u)throws Exception {
        var ai=(AIController)u.controller();
        if(fallback.get(ai) instanceof AIController delegate)ai=delegate;
        int main=CheckWaveAI.key((Teamc)target.get(ai));
        int escort=ai instanceof FlyingFollowAI follow?CheckWaveAI.key(follow.following):-1;
        CheckFallingSave.check("main target",in.readInt(),main);
        CheckFallingSave.check("leader",in.readInt(),escort);
        if(main!=-1)tracking++;
        if(escort!=-1)leaders++;
    }
    static void run(Path dir,int kind,int path)throws Exception{
        String name="orders-"+kind+"-"+path;
        Time.clear();
        Time.time=0f;
        CheckWorldSave.load(dir.resolve(name+".msav"));
        var u=Groups.unit.index(0);
        var foe=Groups.unit.index(1);
        var ally=path==9?Groups.unit.index(2):null;
        var expectedController=path<7?"CommandAI":switch(kind){
            case 24 -> "DefenderAI";
            case 35,36,37,58,59,60 -> "BuilderAI";
            case 52,54 -> "FlyingFollowAI";
            default -> "FlyingAI";
        };
        if(u.dead || u.health>0 || u.type.id!=kind ||
            !u.controller().getClass().getSimpleName().equals(expectedController))
            throw new AssertionError(name+" controller="+u.controller()+" hp="+u.health+" dead="+u.dead);
        CommandAI ai=path<7?(CommandAI)u.controller():null;
        if(path<4){
            var player=Player.create();
            player.name="pilot";
            player.team(Team.sharded);
            var ids=new int[]{u.id};
            var dest=path==3?new Vec2(105f,164f):new Vec2(265.5f,233.25f);
            InputHandler.commandUnits(player,ids,null,path==1||path==2?foe:null,dest,false,true);
            if(path==3)InputHandler.commandUnits(player,ids,null,null,new Vec2(240f,55f),true,true);
        }
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve(name+".bin"))))){
            for(int t=0; t<120; t++){
                CheckFallingSave.context=name+" t="+t;
                if(t>0){
                    Vars.state.updateId++;
                    Time.time=1000f+t;
                    Vars.state.teams.updateTeamStats();
                    if(t==1)arc.math.Mathf.rand.setSeed(854);
                    CheckFallingSave.step();
                    ticks++;
                }
                int launched=0;
                int expected=in.readUnsignedByte();
                for(var unit:Groups.unit.copy()){
                    if(unit==u||unit==foe||unit==ally)continue;
                    if(++launched>expected)throw new AssertionError(CheckFallingSave.context+" unexpected "+unit.type);
                    CheckFallingSave.check("missile",in.readShort(),unit.type.id);
                    CheckFallingSave.check("side",in.readUnsignedByte(),unit.team.id);
                    unit.remove();
                    missiles++;
                }
                CheckFallingSave.check("launch count",expected,launched);
                CheckFallingSave.check("population",in.readUnsignedShort(),Groups.unit.size());
                CheckFallingSave.check("kills",in.readInt(),Vars.state.stats.enemyUnitsDestroyed);
                for(var unit:Groups.unit.copy())CheckFallingSave.body(in,unit);
                CheckFallingSave.sync(in,true);
                if(path>=14)CheckFallingBuild.sample(in,u);
                if(!u.isAdded())break;
                if(path>=7)locks(in,u);
                CheckFallingSave.check("queued",in.readUnsignedShort(),ai==null?0:ai.commandQueue.size);
                CheckFallingSave.check("attack",in.readInt(),ai==null||ai.attackTarget==null?-1:ai.attackTarget.id());
                if(ai!=null && ai.attackTarget!=null)attacks++;
                if(ai!=null && ai.commandQueue.any())queued++;
            }
            if(u.isAdded()||in.read()!=-1)throw new AssertionError(name+" incomplete flight");
        }
        cases++;
    }

    public static void main(String[] args)throws Exception{
        var dir=Path.of(args[0]);
        Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods=new mindustry.mod.Mods();
        Vars.collisions=new EntityCollisions();
        for(int kind:new int[]{15,16,18,24,52,54}){
            for(int path=0;path<7;path++)run(dir,kind,path);
        }
        if(cases!=42||ticks!=2058||attacks!=882||queued!=44||missiles!=7||
            CheckFallingSave.bodies!=4158||CheckFallingSave.replicated!=4158||
            CheckFallingSave.mounts!=4459||CheckFallingSave.shooting!=2285)
            throw new AssertionError("incomplete command trace");
        target=AIController.class.getDeclaredField("target");
        fallback=AIController.class.getDeclaredField("fallback");
        target.setAccessible(true);
        fallback.setAccessible(true);
        var failures=new java.util.ArrayList<String>();
        for(int kind:new int[]{15,16,17,18,19,20,21,22,23,24,35,36,37,50,51,52,54,58,59,60}){
            for(int path=7;path<10;path++){
                try{run(dir,kind,path);}
                catch(AssertionError error){failures.add(error.getMessage());}
            }
        }
        if(!failures.isEmpty())throw new AssertionError(String.join("\n",failures));
        if(cases!=102||ticks!=4998||missiles!=10||tracking!=1267||leaders!=96||
            CheckFallingSave.bodies!=11098||CheckFallingSave.replicated!=11098||
            CheckFallingSave.mounts!=10633||CheckFallingSave.shooting!=5296)
            throw new AssertionError("incomplete wave trace");
        for(int kind:new int[]{35,36,37,58,59,60}){
            for(int path=10;path<14;path++){
                try{run(dir,kind,path);}
                catch(AssertionError error){failures.add(error.getMessage());}
            }
        }
        if(!failures.isEmpty())throw new AssertionError(String.join("\n",failures));
        if(cases!=126||ticks!=6174||missiles!=10||tracking!=1786||leaders!=96||
            CheckFallingSave.bodies!=13474||CheckFallingSave.replicated!=13474||
            CheckFallingSave.mounts!=12985||CheckFallingSave.shooting!=6238)
            throw new AssertionError("incomplete builder trace");
        new CheckFallingTargets().run(dir);
        new CheckFallingControl().run(dir);
        System.out.println("OK falling orders build="+Version.buildString()+" cases="+cases+
            " ticks="+ticks+" attacks="+attacks+" queued="+queued+
            " missiles="+missiles+" bodies="+CheckFallingSave.bodies+" syncs="+CheckFallingSave.replicated+
            " mounts="+CheckFallingSave.mounts+" shooting="+CheckFallingSave.shooting+
            " targets="+tracking+" leaders="+leaders);
    }
}
