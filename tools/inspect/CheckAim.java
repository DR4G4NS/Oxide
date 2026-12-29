import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.ai.types.LogicAI;
import mindustry.content.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.LUnitControl;
import mindustry.type.weapons.*;

/** Compare LogicAI.updateWeapons, the shooting turn and WeaponsComp.aim. */
public final class CheckAim {
    static int failed,kind,i;
    static final Set<String> seen=new TreeSet<>();
    static void check(String field,float expected,float actual) {
        if(Math.abs(expected-actual)<=0.0005f)return;
        failed++;
        if(seen.add(kind+"/"+field) && seen.size()<35)
            System.err.println(kind+" i="+i+" "+field+" Rust="+expected+" JAR="+actual);
    }
    static void flag(String field,boolean expected,boolean actual){check(field,expected?1:0,actual?1:0);}
    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Vars.world.tile(2,2).setBlock(Blocks.microProcessor,Team.sharded,0);
        int checked=0,cases=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"bullet-controller-aim-"+Version.buildString()+".bin"))))){
            for(int scenario=0;scenario<2;scenario++)for(var type:Vars.content.units()){
                int n=type.weapons.count(w -> w.controllable && !w.shootOnDeath && !w.noAttack && !(w instanceof RepairBeamWeapon) && !(w instanceof PointDefenseWeapon));
                if(n==0)continue;
                kind=in.readShort();
                check("kind",kind,type.id);
                check("mounts",in.readUnsignedByte(),n);
                int[] indices=new int[n];
                for(int j=0;j<n;j++)indices[j]=in.readUnsignedByte();
                var u=type.create(Team.sharded);
                u.set(80,86);
                var pointer=type.create(Team.sharded);
                pointer.set(80,86);
                var ai=new LogicAI();
                u.controller(ai);
                ai.controller=Vars.world.build(2,2);
                ai.controlTimer=600;
                var target=UnitTypes.dagger.create(Team.crux);
                for(i=0;i<72;i++){
                    Time.update();
                    u.rotation=in.readFloat();
                    u.deltaX=in.readFloat();
                    u.deltaY=in.readFloat();
                    float x=in.readFloat(),y=in.readFloat();
                    target.set(x,y);
                    target.deltaX=in.readFloat();
                    target.deltaY=in.readFloat();
                    ai.mainTarget=target;
                    ai.posTarget.x=x;
                    ai.posTarget.y=y;
                    ai.aimControl=in.readBoolean()?LUnitControl.targetp:LUnitControl.target;
                    ai.shoot=in.readBoolean();
                    ai.boost=in.readBoolean();
                    ai.updateWeapons();
                    flag("isShooting",in.readBoolean(),u.isShooting);
                    check("unit.aimX",in.readFloat(),u.aimX);
                    check("unit.aimY",in.readFloat(),u.aimY);
                    if(ai.shoot && type.omniMovement)ai.updateMovement();
                    check("rotation",in.readFloat(),u.rotation);
                    for(int j:indices){
                        var m=u.mounts[j];
                        flag("shoot"+j,in.readBoolean(),m.shoot);
                        flag("rotate"+j,in.readBoolean(),m.rotate);
                        check("aimX"+j,in.readFloat(),m.aimX);
                        check("aimY"+j,in.readFloat(),m.aimY);
                        checked++;
                    }
                    pointer.aim(x,y,true);
                    check("pointerX",in.readFloat(),pointer.aimX);
                    check("pointerY",in.readFloat(),pointer.aimY);
                    cases++;
                }
            }
            if(in.read()!=-1)throw new AssertionError("Trailing aim records");
        }
        if(failed>0)throw new AssertionError("Aim differences="+failed);
        System.out.println("OK Controller lead build="+Version.buildString()+" cases="+cases+" mounts="+checked);
    }
}
