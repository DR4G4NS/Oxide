import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Bullet;
import mindustry.gen.Groups;

/** Compare every initialized fragment and interval child, including missile launchers. */
public final class CheckSecondary {
    static int failed;
    static final Set<String> reported=new TreeSet<>();

    static void check(int kind,int mode,long seed,String field,float expected,float actual,float tolerance) {
        if(Float.isFinite(actual) && Float.isFinite(expected) && Math.abs(actual-expected)<=tolerance) return;
        ++failed;
        if(reported.add(kind+"/"+mode+"/"+field) && reported.size()<28)
            System.err.println("parent="+kind+" mode="+mode+" seed="+seed+" "+field+" Rust="+expected+" JAR="+actual);
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        int cases=0,total=0,missiles=0;
        var dir=Path.of(args[0]);
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("bullet-children.bin")))){
            while(in.available()>0){
                int kind=in.readShort(),mode=in.readUnsignedByte();
                long seed=in.readLong();
                float angle=in.readFloat();
                Time.clear();
                Time.time=240;
                Time.setInternalTime(240);
                Groups.isClearing=true;
                Groups.bullet.clear();
                Groups.unit.clear();
                Groups.isClearing=false;
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                var type=Vars.content.bullet(kind);
                var parent=Bullet.create();
                parent.type=type;
                parent.team=Team.sharded;
                parent.set(120,128);
                parent.initVel(angle,0);
                Mathf.rand.setSeed(seed);
                switch(mode) {
                    case 0 -> type.createFrags(parent,120,128);
                    case 1 -> type.updateBulletInterval(parent);
                    case 2 -> type.hit(parent,120,128,false);
                    case 3 -> type.create(null,Team.sharded,120,128,angle,-1,1,1,null);
                    default -> throw new AssertionError("mode="+mode);
                }
                var bullets=new ArrayList<Bullet>();
                for(var b:Groups.bullet) bullets.add(b);
                bullets.sort(Comparator.comparingInt(b->b.type.id));
                int size=in.readInt();
                check(kind,mode,seed,"bullet count",size,bullets.size(),0f);
                for(int i=0;i<size;i++){
                    int id=in.readShort();
                    if(i>=bullets.size()){ in.skipNBytes(8*4); continue; }
                    var b=bullets.get(i);
                    check(kind,mode,seed,"id",id,b.type.id,0f);
                    check(kind,mode,seed,"team",Team.sharded.id,b.team.id,0f);
                    float[] actual={b.x,b.y,b.vel.x,b.vel.y,b.damage,b.lifetime,b.aimX,b.aimY};
                    for(int k=0;k<actual.length;k++)
                        check(kind,mode,seed,id+" field "+k,in.readFloat(),actual[k],k==2||k==3 ? 0.000005f : 0.00004f);
                }
                total+=bullets.size();
                int count=in.readInt();
                check(kind,mode,seed,"unit count",count,Groups.unit.size(),0f);
                for(int i=0;i<count;i++){
                    int id=in.readShort();
                    if(i>=Groups.unit.size()){ in.skipNBytes(5*4); continue; }
                    var u=Groups.unit.index(i);
                    check(kind,mode,seed,"unit",id,u.type.id,0f);
                    float[] actual={u.x,u.y,u.rotation,u.vel.x,u.vel.y};
                    for(int k=0;k<actual.length;k++)
                        check(kind,mode,seed,id+" unit field "+k,in.readFloat(),actual[k],0.00005f);
                }
                missiles+=Groups.unit.size();
                if(in.readLong()!=Mathf.rand.nextLong()) check(kind,mode,seed,"RNG",0,1,0);
                ++cases;
            }
            if(in.read()!=-1||cases!=176) throw new AssertionError("Incomplete secondary trace "+cases);
        }
        System.out.println("Secondary cases="+cases+" bullets="+total+" missiles="+missiles);
        if(failed!=0) throw new AssertionError("Child mismatches="+failed+" fields="+reported.size());
        System.out.println("OK Secondary projectiles build="+Version.buildString());
    }
}
