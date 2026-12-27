import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.gen.*;
import mindustry.ai.types.FlyingAI;
import mindustry.game.Team;

/** A fixed target isolates the real FlyingAI pilot, velocity and weapon update. */
public final class CheckFlights {
    static class Attack extends FlyingAI {
        Building core;
        @Override public boolean retarget(){return true;}
        @Override public Teamc findMainTarget(float x,float y,float r,boolean air,boolean ground){return core;}
        @Override public Teamc findTarget(float x,float y,float r,boolean air,boolean ground){return core;}
    }
    static int kind,tick,failed;
    static DataInputStream in;
    static final Set<String> seen=new HashSet<>();
    static void diff(String key,Object expected,Object actual){
        failed++;
        if(seen.add(kind+"/"+key))System.err.println(kind+" t="+tick+" "+key+" Rust="+expected+" JAR="+actual);
    }
    static void check(String key,float actual) throws IOException{
        float expected=in.readFloat();
        if(!(Math.abs(expected-actual)<=0.0005f))diff(key,expected,actual);
    }
    public static void main(String[] args) throws Exception{
        Version.init();
        CheckTerrain.init();
        Vars.world.resize(128,128).fill();
        var tile=Vars.world.tile(64,64);
        tile.setBlock(Blocks.coreShard,Team.sharded,0);
        Vars.indexer.addIndex(tile);
        Vars.state.teams.registerCore((mindustry.world.blocks.storage.CoreBlock.CoreBuild)tile.build);
        tile.build.health=50000;
        int total=0;
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"bullet-flights.bin"))))){
            in=stream;
            for(int id:new int[]{15,16,23}){
                kind=id;
                var u=Vars.content.unit(id).create(Team.crux);
                u.set(612,512);u.rotation=180;u.id=1450;
                var ai=new Attack();ai.core=tile.build;
                u.controller(ai);u.add();u.updateLastPosition();
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                Mathf.rand.setSeed(1111);
                Time.time=240;Time.setInternalTime(240);
                for(tick=1;tick<=480;tick++){
                    Time.update();
                    u.updateLastPosition();
                    u.update();
                    var m=u.mounts[0];
                    check("x",u.x);check("y",u.y);
                    check("vx",u.vel.x);check("vy",u.vel.y);
                    check("rotation",u.rotation);
                    check("aimX",m.aimX);check("aimY",m.aimY);
                    check("reload",m.reload);
                    boolean shoot=in.readBoolean();
                    if(m.shoot!=shoot)diff("trigger",shoot,m.shoot);
                    int count=in.readUnsignedByte();
                    if(count!=Groups.bullet.size())diff("count",count,Groups.bullet.size());
                    total+=Groups.bullet.size();
                    for(int j=0;j<count;j++){
                        if(j>=Groups.bullet.size()){
                            in.skipNBytes(26);
                            continue;
                        }
                        var b=Groups.bullet.index(j);
                        int bullet=in.readShort();
                        if(b.type.id!=bullet)diff("bullet",bullet,b.type.id);
                        check("x0",b.x);check("y0",b.y);check("dx",b.vel.x);check("dy",b.vel.y);
                        check("damage",b.damage);check("lifetime",b.lifetime);
                    }
                    Groups.isClearing=true;
                    Groups.bullet.clear();
                    Groups.isClearing=false;
                }
                long rng=in.readLong(),actual=Mathf.rand.nextLong();
                if(rng!=actual)diff("rng",rng,actual);
                u.remove();Time.clear();
            }
            if(in.read()!=-1)throw new AssertionError("Trailing flight records");
        }
        System.out.println("Release count="+total);
        if(failed!=0)throw new AssertionError("Flight differences="+failed);
        System.out.println("OK FlyingAI build="+Version.buildString()+" ticks=1440");
    }
}
