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
 * projectiles keeps references and trigger changes independently visible.
 * A separate Vela trace also runs weapon updates through beam creation. */
public final class CheckLogicTargets {
    private final Map<String,Integer> mismatches=new TreeMap<>();
    private int kind, ship, step, count, sensors, triggers, bullets, bodies;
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

    private void update(Unit unit) throws IOException {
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

    // The scripted Bullet is a team object even though it has no health.
    // Leave its last Hitboxc sample intact after removal, without pooling it.
    private void moving() throws IOException {
        kind = in.readShort();
        ship = in.readShort();
        var exec = CheckLogicOrders.executor(kind);
        var unit = (Unit)exec.unit.obj();
        unit.rotation = 0f;
        for(var mount : unit.mounts) mount.reload = 60f;
        unit.updateLastPosition();
        var other = Vars.content.unit(0).create(Team.crux);
        other.set(96f, 112f);
        other.add();
        other.updateLastPosition();
        var shot = Bullet.create();
        shot.team = Team.crux;
        shot.type = other.type.weapons.first().bullet;
        shot.hitSize = shot.type.hitSize;
        shot.set(96f, 112f);
        shot.updateLastPosition();
        for(step = 0; step < 32; step++){
            Time.delta = in.readFloat();
            unit.set(in.readFloat(), in.readFloat());
            unit.vel.set(0.875f, -1.125f);
            unit.updateLastPosition();
            float x = in.readFloat(), y = in.readFloat();
            if(step < 12){
                shot.set(x, y);
                shot.updateLastPosition();
            }
            if(step < 26){
                other.set(x, y);
                other.vel.set(0.875f, -1.125f);
                other.updateLastPosition();
            }else if(step == 26){
                other.remove();
            }
            sensors(unit, "before");
            switch(step){
                case 0, 6, 8 -> issue(exec, shot, step != 6);
                case 15, 21, 24 -> issue(exec, other, step != 21);
                case 29 -> issue(exec, Vars.world.build(2, 2), true);
                case 31 -> issue(exec, null, false);
            }
            update(unit);
            if(unit.mounts[0].rotate && step < 29){
                if(step < 15) bullets++;
                else bodies++;
            }
        }
        unit.remove();
    }

    // Run the complete shooter turn while a processor-supplied target
    // crosses the beam. The shot group advances through scheduled callbacks
    // only. This isolates aiming and the slow status from contact damage.
    private void vela() throws IOException {
        Time.clear();
        Time.setInternalTime(239);
        Time.time = 239;
        Time.delta = 1f;
        kind = 8;
        var exec = CheckLogicOrders.executor(kind);
        var unit = (Unit)exec.unit.obj();
        unit.rotation = 0f;
        unit.updateLastPosition();
        var shot = Bullet.create();
        shot.team = Team.crux;
        shot.type = Vars.content.unit(0).weapons.first().bullet;
        shot.hitSize = shot.type.hitSize;
        shot.set(144f, 80f);
        shot.updateLastPosition();
        Vars.collisions = new mindustry.entities.EntityCollisions();
        arc.Core.audio = new arc.mock.MockAudio();
        arc.Core.camera = new arc.graphics.Camera();
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        int slow = 0, charging = 0, beams = 0;
        for(step = 0; step < 64; step++){
            Time.update();
            shot.set(in.readFloat(), in.readFloat());
            shot.updateLastPosition();
            if(step == 0) issue(exec, shot, true);
            unit.update();
            sensors(unit, "Vela");
            var mount = unit.mounts[0];
            check("rotation", in.readFloat(), unit.rotation);
            check("speed", in.readFloat(), unit.speedMultiplier());
            check("aimX", in.readFloat(), mount.aimX);
            check("aimY", in.readFloat(), mount.aimY);
            check("reload", in.readFloat(), mount.reload);
            check("warmup", in.readFloat(), mount.warmup);
            check("charging", in.readBoolean() ? 1 : 0, mount.charging ? 1 : 0);
            check("beam", in.readBoolean() ? 1 : 0, mount.bullet != null ? 1 : 0);
            check("shots", in.readInt(), mount.totalShots);
            if(unit.speedMultiplier() < 1f) slow++;
            if(mount.charging) charging++;
            if(mount.bullet != null) beams++;
        }
        unit.remove();
        if(in.read() != -1 || slow != 63 || charging != 39 || beams != 25 || !mismatches.isEmpty())
            throw new AssertionError("Vela slow=" + slow + " charging=" + charging +
                " beam=" + beams + " differences=" + mismatches);
        System.out.println("OK targetp Vela slow=" + slow + " charging=" + charging + " beam=" + beams);
    }

    private static void compareMotion(Path dir) throws IOException {
        var input = dir.resolve("logic-motion-" + Version.buildString() + ".bin");
        try(var stream = new DataInputStream(new BufferedInputStream(Files.newInputStream(input)))){
            var test = new CheckLogicTargets(stream);
            while(stream.available() > 0) test.moving();
            if(test.count != 1536 || test.sensors != 13824 || test.bullets != 613 ||
                test.bodies != 506 || !test.mismatches.isEmpty())
                throw new AssertionError("targetp motion steps=" + test.count + " bullets=" + test.bullets +
                    " units=" + test.bodies + " differences=" + test.mismatches);
            System.out.println("OK targetp motion steps=" + test.count + " sensors=" + test.sensors +
                " bullets=" + test.bullets + " units=" + test.bodies);
        }finally{
            Time.delta = 1f;
        }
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
            update(unit);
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
        compareMotion(dir);
        var live = dir.resolve("logic-vela-" + Version.buildString() + ".bin");
        try(var stream = new DataInputStream(new BufferedInputStream(Files.newInputStream(live)))){
            new CheckLogicTargets(stream).vela();
        }
    }

    public static void main(String[] args) throws Exception {
        CheckLogicOrders.init();
        compare(Path.of(args[0]));
    }
}
