import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;

/** Observe the unit sensors around targetp. Advancing weapons without firing
 * projectiles keeps stale references and trigger changes independently visible. */
public final class CheckLogicTargets {
    private final Map<String,Integer> mismatches=new TreeMap<>();
    private int kind, ship, step, count, sensors, triggers;
    private final DataInputStream in;

    private CheckLogicTargets(DataInputStream in){this.in=in;}

    private void check(String field, float rust, float jar){
        if(Math.abs(rust-jar)<=0.0005f)return;
        if(mismatches.merge(field,1,Integer::sum)==1)
            System.err.printf("unit=%d ship=%d step=%d %s Rust=%s JAR=%s%n",kind,ship,step,field,rust,jar);
    }

    private void sensors(Unit unit,String phase) throws IOException {
        for(var access:new LAccess[]{LAccess.shooting,LAccess.shootX,LAccess.shootY}){
            check(phase+" "+access,in.readFloat(),(float)unit.sense(access));
            sensors++;
        }
    }

    private static void issue(LExecutor exec,Object target,boolean shoot){
        var zero=CheckLogicControl.num(0);
        new LExecutor.UnitControlI(LUnitControl.targetp,CheckLogicControl.obj(target),
            CheckLogicControl.num(shoot?1:0),zero,zero,zero).run(exec);
    }

    private void trace() throws IOException {
        kind=in.readShort();
        ship=in.readShort();
        var exec=CheckLogicOrders.executor(kind);
        var unit=(Unit)exec.unit.obj();
        unit.rotation=0f;
        // Adding the unit computed a displacement from the origin.
        // Both stationary shooters start this sample after that first step.
        unit.deltaX=unit.deltaY=0f;
        var target=Vars.content.unit(ship).create(Team.crux);
        target.spawnedByCore=true;
        target.add();
        var pilot=Player.create();
        pilot.team(Team.crux);
        pilot.unit(target);
        target.deltaX=1.25f;
        target.deltaY=0.5f;
        var other=Vars.content.unit(0).create(Team.crux);
        for(step=0;step<18;step++){
            Time.delta=1f;
            float x=step==2?1056:103+step, y=120-step;
            if(step<6)target.set(x,y);
            if(step==6)target.remove();
            if(step==9)other.add();
            if(step>=9 && step<12){
                other.set(x,y);
                other.deltaX=-1f;
                other.deltaY=0.25f;
            }
            if(step==12)other.remove();
            sensors(unit,"before");
            switch(step){
                case 0,4,5 -> issue(exec,target,step!=4);
                case 7,8,17 -> issue(exec,null,step==7);
                case 9 -> issue(exec,other,true);
                case 14,15,16 -> issue(exec,Vars.world.build(2,2),step!=15);
            }
            sensors(unit,"issued");
            var ai=(LogicAI)unit.controller();
            ai.updateWeapons();
            if(ai.shoot && unit.type.omniMovement)ai.updateMovement();
            if(unit.isShooting)triggers++;
            sensors(unit,"updated");
            check("rotation",in.readFloat(),unit.rotation);
            var mount=unit.mounts[0];
            check("rotate",in.readBoolean()?1:0,mount.rotate?1:0);
            check("aimX",in.readFloat(),mount.aimX);
            check("aimY",in.readFloat(),mount.aimY);
            count++;
        }
        unit.remove();
    }

    static void compare(Path dir) throws Exception {
        Version.init();
        var input=dir.resolve("logic-targets-"+Version.buildString()+".bin");
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(input)))){
            var test=new CheckLogicTargets(stream);
            while(stream.available()>0)test.trace();
            if(test.count!=1296 || test.sensors!=11664 || test.triggers==0 || !test.mismatches.isEmpty())
                throw new AssertionError("targetp steps="+test.count+" differences="+test.mismatches);
            System.out.println("OK targetp steps="+test.count+" sensors="+test.sensors+" triggers="+test.triggers);
        }
    }

    public static void main(String[] args) throws Exception {
        CheckLogicOrders.init();
        compare(Path.of(args[0]));
    }
}
