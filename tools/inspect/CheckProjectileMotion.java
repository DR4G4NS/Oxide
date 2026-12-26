import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.TreeSet;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.content.UnitTypes;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Bullet;
import mindustry.gen.Groups;

/** Compares moving rounds from initialized content against the authoritative integrator. */
public final class CheckProjectileMotion {
    static final TreeSet<Integer> failing = new TreeSet<>();
    static int samples, failed;

    static void sample(DataInputStream in, Bullet b) throws IOException {
        float[] actual = {b.x,b.y,b.vel.x,b.vel.y,b.time,b.lifetime};
        for(int i=0; i<actual.length; i++){
            float expected = in.readFloat();
            float tol = (i==2 || i==3) ? 0.000003f : 0.00006f;
            if(!Float.isFinite(actual[i]) || Math.abs(expected-actual[i])>tol) {
                if(failing.add((int)b.type.id) && failing.size()<16)
                    System.err.println("id="+b.type.id+" entity="+b.id+" time="+b.time+" field="+i+" Rust="+expected+" JAR="+actual[i]);
                ++failed;
            }
        }
        ++samples;
    }

    static void flight(Path dir) throws IOException {
        var owner=UnitTypes.dagger.create(Team.sharded);
        owner.aimX=180f;
        owner.aimY=129f;
        int cases=0;
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("bullet-motion.bin")))){
            while(in.available()>0){
                int kind=in.readShort(), id=in.readInt();
                float angle=in.readFloat(), vel=in.readFloat(), life=in.readFloat();
                owner.vel.set(in.readFloat(),in.readFloat());
                int updates=in.readInt();
                Groups.bullet.clear();
                Mathf.rand.setSeed(1234);
                var type=Vars.content.bullet(kind);
                Bullet b=type.create(owner, Team.sharded,120,120,angle,-1,vel,life,null);
                if(b==null) throw new AssertionError("No flying bullet id="+kind);
                b.id=id;
                sample(in,b);
                for(int t=1; t<=updates;t++){
                    Time.time=t;
                    b.update();
                    sample(in,b);
                }
                cases++;
            }
            if(in.read()!=-1 || cases!=500) throw new AssertionError("Incomplete flight trace "+cases);
        }
        System.out.println("Bullet.update types="+(cases/4)+" launches="+cases+" samples="+samples);
    }

    static void tracking(Path dir) throws IOException {
        int cases=0;
        var foe=UnitTypes.dagger.create(Team.crux);
        foe.set(168f,110f);
        foe.add();
        Vars.world.tile(22,18).setBlock(Blocks.copperWall,Team.crux,0);
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        var path=dir.resolve("bullet-aim-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(Files.newInputStream(path))){
            while(in.available()>0){
                int kind=in.readShort(), id=in.readInt();
                float aimX=in.readFloat(), aimY=in.readFloat();
                int updates=in.readInt();
                Groups.bullet.clear();
                Bullet b=Vars.content.bullet(kind).create(null,Team.sharded,42,128,0,-1,1,1,null,null,aimX,aimY);
                b.id=id;
                for(int tick=1;tick<=updates;tick++){
                    Time.time=tick;
                    b.update();
                    sample(in,b);
                }
                ++cases;
            }
            if(in.read()!=-1 || cases!=10) throw new AssertionError("Incomplete guidance trace");
        }
    }

    static void flak(Path dir) throws IOException {
        int cases=0;
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("bullet-flak.bin")))){
            while(in.available()>0){
                int kind=in.readShort(),id=in.readInt();
                float launched=in.readFloat();
                var foe=Vars.content.unit(in.readShort()).create(Team.crux);
                float x=in.readFloat();
                int ticks=in.readInt();
                Time.clear();
                Groups.bullet.clear();
                Time.time=launched;
                Time.setInternalTime(launched);
                foe.set(x,128);
                foe.add();
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                var b=Vars.content.bullet(kind).create(null,Team.sharded,80,128,0,-1,1,1,null,null,x,128);
                b.id=id;
                int tick=0;
                while(b.isAdded() && ++tick<120){
                    b.updateLastPosition();
                    b.update();
                    Time.update();
                }
                if(tick!=ticks && ++failed<20)
                    System.err.println("flak id="+kind+" launch="+launched+" foe="+foe.type+" x="+x+" ticks="+ticks+"/"+tick);
                ++cases;
                foe.remove();
            }
            if(in.read()!=-1 || cases!=132) throw new AssertionError("Incomplete flak trace");
        }
        System.out.println("Flak proximity and timers cases="+cases);
    }

    static void artillery(Path dir) throws IOException {
        Vars.world.tile(15,16).setBlock(Blocks.coreShard,Team.sharded,0);
        var core=Vars.world.build(15,16);
        var alpha=UnitTypes.alpha.create(Team.sharded);
        alpha.set(120,138);
        alpha.add();
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        int cases=0;
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("bullet-artillery.bin")))){
            while(in.available()>0){
                int kind=in.readShort(), id=in.readInt();
                float x=in.readFloat(), y=in.readFloat(), lifetime=in.readFloat();
                int ticks=in.readInt();
                float expected=in.readFloat();
                float health=in.readFloat(),vx=in.readFloat(),vy=in.readFloat();
                var type=Vars.content.bullet(kind);
                float speed=kind==32 ? 0.8f : 1f;
                float angle=arc.math.Angles.angle(x,y,120,128)+(kind==32 ? -2.5f : 0f);
                float life=type.scaleLife ? Mathf.clamp(Mathf.dst(x,y,120,128)/type.range) : 1f;
                Time.clear();
                Groups.bullet.clear();
                core.health=6000;
                alpha.health=350f;
                alpha.vel.setZero();
                var b=type.create(null,Team.crux,x,y,angle,-1,speed,life,null,null,120,128);
                b.id=id;
                int tick=0;
                while(b.isAdded() && ++tick<120){
                    b.lastX=b.x;
                    b.lastY=b.y;
                    b.update();
                    Time.update();
                }
                Time.update();
                if(Math.abs(health-alpha.health)>0.0002f || Math.abs(vx-alpha.vel.x)>0.000002f || Math.abs(vy-alpha.vel.y)>0.000002f) {
                    if(++failed<15) System.err.println("splash id="+kind+" dx="+(x-120)+" dy="+(y-128)+" health="+health+"/"+alpha.health+
                        " vel="+vx+","+vy+"/"+alpha.vel);
                }
                if(tick!=ticks || Math.abs(expected-core.health)>0.001f || Math.abs(lifetime-b.lifetime)>0.00001f) {
                    if(++failed<15) System.err.println("artillery id="+kind+" dx="+(x-120)+" dy="+(y-128)+" tick="+ticks+"/"+tick+
                        " health="+expected+"/"+core.health+" life="+lifetime+"/"+b.lifetime);
                }
                ++cases;
            }
            if(in.read()!=-1 || cases!=72) throw new AssertionError("Incomplete artillery trace");
        }
        System.out.println("Core impacts and tile damage cases="+cases);
        Vars.world.tile(15,16).setAir();
        alpha.remove();
    }

    public static void main(String[] args) throws IOException {
        Version.init();
        CheckTerrain.init();
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        flight(Path.of(args[0]));
        flak(Path.of(args[0]));
        artillery(Path.of(args[0]));
        tracking(Path.of(args[0]));
        if(failed>0) throw new AssertionError("differences="+failed+" bullet types="+failing);
        System.out.println("OK Bullet motion and guidance build="+Version.buildString()+" samples="+samples);
    }
}
