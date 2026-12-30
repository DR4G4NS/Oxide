import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.StatusEffects;
import mindustry.game.Team;
import mindustry.gen.*;

/** Compare the controlled unit group itself, before the player group
 * advances a respawn timer. No new avatar is requested in this test. */
final class CheckCoreEffects {
    static void run(Path dir)throws Exception{
        var trace=new CheckFallingEffects();
        var original=Vars.net;
        int cases=0,deaths=0,removed=0,present=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("core-effects.bin"))))){
            while(in.available()>0){
                Groups.clear();
                Time.clear();
                Time.time=0;
                Time.delta=1;
                var type=Vars.content.unit(in.readShort());
                int mode=in.readUnsignedByte();
                var u=type.create(Team.sharded);
                var p=Player.create();
                p.team(Team.sharded);
                trace.net.uid=in.readInt();
                u.id=trace.net.uid;
                u.spawnedByCore=true;
                u.set(120,160);
                u.add();
                p.unit(u);
                p.add();
                if(!p.isValidController() || u.getPlayer()!=p || !u.isAdded() || !u.spawnedByCore || u.elevation!=1)
                    throw new AssertionError("pilot setup "+type);
                u.health=0.166f;
                u.shield=mode==3?0.01f:mode==4?0.34f:0f;
                if(mode==2)u.apply(StatusEffects.overdrive,50f);
                if(mode!=5)u.apply(StatusEffects.burning,mode==4?5f:2f);
                if(mode==1)u.apply(StatusEffects.overdrive,50f);
                Vars.net=trace.net;
                for(int tick=1;tick<=60;tick++){
                    trace.where=type+" mode="+mode+" t="+tick;
                    trace.net.sequence=0;
                    Time.update();
                    Time.time=tick;
                    Vars.state.updateId++;
                    Vars.state.teams.updateTeamStats();
                    if(mode>=5 && tick==1)u.damagePierce(0.666f);
                    if(u.isAdded())u.update();
                    if(!u.dead && (p.dead() || u.getPlayer()!=p))throw new AssertionError("lost pilot "+trace.where);
                    int events=trace.net.sequence;
                    if(events==1)deaths++;
                    if(events==2)removed++;
                    if(u.isAdded())present++;
                    trace.check("events",in.readUnsignedByte(),events);
                    trace.check("dead",in.readBoolean()?1:0,u.dead?1:0);
                    boolean active=in.readBoolean();
                    trace.check("present",active?1:0,u.isAdded()?1:0);
                    if(!active)continue;
                    trace.check("health",in.readFloat(),u.health);
                    trace.check("shield",in.readFloat(),u.shield);
                    trace.check("elevation",in.readFloat(),u.elevation);
                    trace.check("fire",in.readFloat(),u.getDuration(StatusEffects.burning));
                    trace.check("overdrive",in.readFloat(),u.getDuration(StatusEffects.overdrive));
                }
                Vars.net=original;
                cases++;
            }
        }finally{Vars.net=original;}
        System.out.println("Core effects cases="+cases+" deaths="+deaths+" removed="+removed+" present="+present);
        if(cases!=42 || deaths!=30 || removed!=30 || present!=2388 || !trace.errors.isEmpty())throw new AssertionError(trace.errors);
    }
}
