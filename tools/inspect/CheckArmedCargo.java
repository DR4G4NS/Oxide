import arc.math.geom.Vec2;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;

/** Replay armed cargo orders with a moving ground threat removed at tick 91. */
final class CheckArmedCargo {
    static int differences, reported, triggers, ticks, cases;
    static String label;
    static boolean failed;
    static void mismatch(String text) {
        differences++;
        if(!failed && ++reported<=36)System.err.println(label+" "+text);
        failed=true;
    }
    static void check(int index,float rust,float official){
        if(rust!=official)mismatch("field="+index+" Oxide="+rust+" JAR="+official);
    }
    static void trace(DataInputStream in) throws Exception {
        Vars.state=new GameState();
        Vars.state.rules.waves=true;
        Vars.state.rules.unitCap=1000;
        Groups.init();
        Groups.resize(-250,-250,820,820);
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        int kind=in.readShort(),command=in.readUnsignedByte(),mode=in.readUnsignedByte();
        Unit u=Vars.content.unit(kind).create(Team.sharded);
        u.id=in.readInt();
        u.set(76f,150f);
        u.rotation=15f;
        u.add();
        u.updateLastPosition();
        var foe=Vars.content.unit(0).create(Team.crux);
        foe.id=in.readInt();
        foe.set(140,185);
        foe.add();
        var ai=u.command();
        ai.command(switch(command){
            case 5 -> UnitCommand.enterPayloadCommand;
            case 6 -> UnitCommand.loadUnitsCommand;
            case 7 -> UnitCommand.loadBlocksCommand;
            case 8 -> UnitCommand.unloadPayloadCommand;
            case 9 -> UnitCommand.loopPayloadCommand;
            default -> throw new AssertionError();
        });
        if(ai.command.id!=command || !u.type.commands.contains(ai.command))throw new AssertionError("illegal command");
        ai.commandPosition(new Vec2(262f,161f));
        if(mode>0)ai.setStance(UnitStance.holdFire);
        if(mode>1)ai.setStance(UnitStance.patrol);
        if(mode>2)ai.setStance(UnitStance.pursueTarget);
        failed=false;
        cases++;
        for(int t=1;t<=180;t++){
            Time.delta=1f;
            Time.update();
            Time.time=1000f+t;
            if(t==91)foe.remove();
            if(t<91){
                foe.set(in.readFloat(),in.readFloat());
                if(t==1)foe.updateLastPosition();
            }
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            u.update();
            ticks++;
            label=u.type.name+" command="+command+" mode="+mode+" tick="+t;
            String detail=CheckUnitFocus.compare(in,u,t);
            if(detail!=null)mismatch(detail);
            check(-1,in.readInt(),ai.attackTarget==null?-1:ai.attackTarget.id());
            check(-2,in.readUnsignedByte(),ai.commandQueue.size);
            if(u.isShooting)triggers++;
            if(u.isShooting!=in.readBoolean())mismatch("shooting JAR="+u.isShooting);
            float[] state={u.x,u.y,u.vel.x,u.vel.y,u.rotation,ai.targetPos==null?-1f:ai.targetPos.x,
               ai.targetPos==null?-1f:ai.targetPos.y,u.aimX,u.aimY};
            for(int i=0;i<state.length;i++)check(i,in.readFloat(),state[i]);
            for(var mount:u.mounts){
                boolean shoot=in.readBoolean(),rotate=in.readBoolean();
                if(mount.shoot!=shoot || mount.rotate!=rotate)mismatch("mount "+mount.shoot+"/"+mount.rotate);
                check(9,in.readFloat(),mount.aimX);
                check(10,in.readFloat(),mount.aimY);
            }
            for(var b:Groups.bullet)b.hit=true;
            Groups.bullet.clear();
            if(Groups.unit.size()>(t<91?2:1)){
                for(var child:Groups.unit.copy()){
                    if(child!=u && child!=foe){
                        if(child.classId()!=39)throw new AssertionError("unexpected spawned unit "+child.type);
                        child.remove();
                    }
                }
            }
        }
    }
    static void run(String dir) throws Exception {
        var path=Path.of(dir,"armed-cargo-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            while(in.available()>0)trace(in);
        }
        if(cases!=100 || ticks!=18000 || triggers!=1560 || CheckUnitFocus.samples!=800)
            throw new AssertionError("incomplete armed cargo replay");
        System.out.println("Armed cargo cases="+cases+" ticks="+ticks+" triggers="+triggers+" sync="+CheckUnitFocus.samples);
        if(differences!=0)throw new AssertionError("Armed cargo "+differences+" differences in "+reported+" cases");
    }
}
