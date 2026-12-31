import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;

/** MinerAI selects targets independently of its work and delivery phases. */
final class CheckArmedMiners {
    static int differences, reported, triggers, ticks, cases;
    static String label;
    static boolean failed;
    static void mismatch(String text) {
        differences++;
        if(!failed && ++reported<=16)System.err.println(label+" "+text);
        failed=true;
    }
    static void check(int index,float rust,float official){
        if(rust!=official)mismatch("field="+index+" Oxide="+rust+" JAR="+official);
    }
    static void trace(DataInputStream in) throws Exception {
        Groups.init();
        var core=CheckMinerFlight.arena(40,36<<16|26);
        Vars.state.rules.waves=true;
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Time.time=1000f;
        Unit u=Vars.content.unit(in.readShort()).create(Team.sharded);
        boolean hold=in.readBoolean();
        u.id=in.readInt();
        u.set(170f,192f);
        u.rotation=110f;
        u.add();
        u.updateLastPosition();
        var foe=Vars.content.unit(0).create(Team.crux);
        foe.id=in.readInt();
        foe.set(208,245);
        foe.add();
        var ai=u.command();
        ai.command(UnitCommand.mineCommand);
        if(hold)ai.setStance(UnitStance.holdFire);
        failed=false;
        cases++;
        for(int t=1;t<=360;t++){
            Time.delta=1f;
            Time.update();
            Time.time=1000f+t;
            if(t==241)foe.remove();
            if(t<241){
                foe.set(in.readFloat(),in.readFloat());
                if(t==1)foe.updateLastPosition();
            }
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            if(t==1)arc.math.Mathf.rand.setSeed(711 + u.type.id);
            u.update();
            ticks++;
            label=u.type.name+" hold="+hold+" tick="+t;
            String detail=CheckUnitFocus.compare(in,u,t);
            if(u.isShooting)triggers++;
            if(u.isShooting!=in.readBoolean())mismatch("shooting JAR="+u.isShooting);
            float[] state={u.aimX,u.aimY,u.x,u.y,u.vel.x,u.vel.y,u.rotation,u.mineTimer,u.elevation};
            for(int i=0;i<state.length;i++)check(i,in.readFloat(),state[i]);
            check(9,in.readInt(),u.mineTile==null?-1:u.mineTile.pos());
            check(10,in.readInt(),core.items.get(Vars.content.item(1)));
            for(var mount:u.mounts){
                boolean shoot=in.readBoolean(),rotate=in.readBoolean();
                if(mount.shoot!=shoot || mount.rotate!=rotate)mismatch("mount "+mount.shoot+"/"+mount.rotate);
                check(11,in.readFloat(),mount.aimX);
                check(12,in.readFloat(),mount.aimY);
            }
            if(detail!=null)mismatch(detail);
            for(var b:Groups.bullet)b.hit=true;
            Groups.bullet.clear();
        }
    }
    static void run(String dir) throws Exception {
        var path=Path.of(dir,"armed-miners-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            while(in.available()>0)trace(in);
        }
        if(cases!=16 || ticks!=5760 || triggers!=3044 || CheckUnitFocus.samples!=224)
            throw new AssertionError("incomplete armed miner replay");
        System.out.println("Armed miner cases="+cases+" ticks="+ticks+" triggers="+triggers+" sync="+CheckUnitFocus.samples);
        if(differences!=0)throw new AssertionError("Armed miners "+differences+" differences in "+reported+" cases");
    }
}
