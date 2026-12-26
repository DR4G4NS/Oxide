import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.core.Version;
import mindustry.gen.*;
import mindustry.ai.types.FlyingAI;
import mindustry.game.Team;

/** Compare wave firing at a core, including charge, beam, burst and release timing.
 * Ground units stay on the firing line. Aircraft with an attack run use the full pilot.
 * Clear projectiles after each launch to separate direct hits from damage on impact.
 */
public final class CheckVolleys {
    static class Attack extends FlyingAI {
        Building core;
        @Override public boolean retarget(){return true;}
        @Override public Teamc findMainTarget(float x,float y,float r,boolean air,boolean ground){return ground ? core : null;}
        @Override public Teamc findTarget(float x,float y,float r,boolean air,boolean ground){return ground ? core : null;}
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
        var tile=Vars.world.tile(40,100);
        tile.setBlock(Blocks.coreShard,Team.sharded,0);
        Vars.indexer.addIndex(tile);
        Vars.state.teams.registerCore((mindustry.world.blocks.storage.CoreBlock.CoreBuild)tile.build);
        int total=0;
        Path path=Path.of(args[0],"bullet-volleys-"+Version.buildString()+".bin");
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            in=stream;
            for(int id:new int[]{3,9,11,12,13,14,15,19,21,22,23,18,25,26,27,28,29}){
                kind=id;
                tile.build.health=6000;
                var u=Vars.content.unit(id).create(Team.crux);
                u.set(320+(u.type.circleTarget ? 100 : 60),800);u.rotation=180;u.id=1450;
                var ai=new Attack();ai.core=tile.build;
                u.controller(ai);u.add();u.updateLastPosition();
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                Mathf.rand.setSeed(1111);
                Time.time=240;Time.setInternalTime(240);
                Map<Integer,Integer> counts=new TreeMap<>();
                for(tick=1;tick<=180;tick++){
                    Time.update();
                    u.updateLastPosition();
                    if(u.type.circleTarget){
                        u.update();
                    }else{
                        u.vel.setZero();
                        ai.updateWeapons();
                        ai.faceTarget();
                        for(var m:u.mounts)m.weapon.update(u,m);
                    }
                    check("health",tile.build.health);
                    int n=in.readUnsignedByte();
                    if(n!=Groups.bullet.size())diff("count",n,Groups.bullet.size());
                    total+=Groups.bullet.size();
                    for(var b:Groups.bullet)counts.merge((int)b.type.id,1,Integer::sum);
                    for(int j=0;j<n;j++){
                        if(j>=Groups.bullet.size()){
                            in.skipNBytes(26);
                            continue;
                        }
                        var b=Groups.bullet.index(j);
                        int bullet=in.readShort();
                        if(b.type.id!=bullet)diff("bullet",bullet,b.type.id);
                        check("x",b.x);check("y",b.y);check("vx",b.vel.x);check("vy",b.vel.y);
                        check("damage",b.damage);check("lifetime",b.lifetime);
                    }
                    Groups.isClearing=true;
                    Groups.bullet.clear();
                    Groups.isClearing=false;
                }
                System.out.println(u.type.name+" core="+tile.build.health+" "+counts);
                u.remove();Time.clear();
            }
            if(in.read()!=-1)throw new AssertionError("Trailing volley records");
        }
        if(failed!=0)throw new AssertionError("Volley differences="+failed);
        System.out.println("OK wave volleys build="+Version.buildString()+" ticks=3060 shots="+total);
    }
}
