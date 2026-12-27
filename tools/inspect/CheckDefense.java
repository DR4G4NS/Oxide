import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.gen.*;
import mindustry.game.Team;
import mindustry.type.weapons.PointDefenseWeapon;

/** Run each initialized point defense mount against the same moving bullet group.
 * Use group pooling between frames so the existing targets expire on the server tick.
 */
public final class CheckDefense {
    static int kind,scenario,tick,failed;
    static DataInputStream in;
    static final Set<String> seen=new HashSet<>();
    static void diff(String key,Object rust,Object actual){
        failed++;
        if(seen.add(kind+"/"+scenario+"/"+key) && seen.size()<=50)
            System.err.println(kind+"/"+scenario+" t="+tick+" "+key+" Rust="+rust+" JAR="+actual);
    }
    static void check(String key,float actual) throws IOException{
        float expected=in.readFloat();
        if(!(Math.abs(expected-actual)<=0.0001f))diff(key,expected,actual);
    }
    static void check(String key,boolean actual) throws IOException{
        boolean expected=in.readBoolean();
        if(actual!=expected)diff(key,expected,actual);
    }
    public static void main(String[] args) throws Exception{
        Version.init();
        CheckTerrain.init();
        Vars.world.resize(128,128).fill();
        int updates=0,interceptions=0;
        var path=Path.of(args[0],"bullet-defense.bin");
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            in=stream;
            for(int id:new int[]{31,33,44}){
                kind=id;
                for(scenario=0;scenario<12;scenario++){
                    var u=Vars.content.unit(id).create(Team.sharded);
                    u.set(432,432);u.rotation=scenario*30;u.add();
                    Vars.state.rules.unitDamageMultiplier=scenario%2==0 ? 1 : 0.75f;
                    Bullet[] bullets=new Bullet[7];
                    for(int i=0;i<bullets.length;i++){
                        int type=i==1 ? 7 : 6;
                        var b=Vars.content.bullet(type).create(null,i==0 ? Team.sharded : Team.crux,432,432,0);
                        b.damage=switch(i){
                            case 2 -> 13;
                            case 3 -> 133;
                            case 4 -> 48;
                            default -> 240;
                        };
                        bullets[i]=b;
                    }
                    Mathf.rand.setSeed(1111);
                    for(tick=1;tick<=96;tick++){
                        Groups.updatePooling();
                        for(int i=0;i<bullets.length;i++){
                            float x=in.readFloat(), y=in.readFloat();
                            if(bullets[i].isAdded())bullets[i].set(x,y);
                        }
                        Groups.bullet.updatePhysics();
                        for(var m:u.mounts){
                            if(!(m.weapon instanceof PointDefenseWeapon))continue;
                            updates++;
                            m.weapon.update(u,m);
                            check("shoot",m.shoot);check("rotate",m.rotate);
                            check("x",m.aimX);check("y",m.aimY);
                            check("rotation",m.rotation);check("targetRotation",m.targetRotation);
                            check("reload",m.reload);check("retarget",m.retarget);
                            check("warmup",m.warmup);
                        }
                        for(int i=0;i<bullets.length;i++){
                            var b=bullets[i];
                            check("live"+i,b.isAdded());
                            check("damage"+i,b.isAdded()?b.damage:0f);
                        }
                    }
                    interceptions+=bullets.length-Groups.bullet.size();
                    long rng=in.readLong(), actual=Mathf.rand.nextLong();
                    if(rng!=actual)diff("rand",rng,actual);
                    Groups.isClearing=true;
                    Groups.bullet.clear();
                    Groups.isClearing=false;
                    u.remove();
                }
            }
            if(in.read()!=-1)throw new AssertionError("Trailing defense records");
        }
        System.out.println("Intercepted="+interceptions);
        if(failed!=0)throw new AssertionError("Defense differences="+failed);
        System.out.println("OK point defense build="+Version.buildString()+" updates="+updates);
    }
}
