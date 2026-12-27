import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.gen.*;
import mindustry.game.Team;
import mindustry.content.UnitTypes;
import mindustry.type.weapons.RepairBeamWeapon.HealBeamMount;

/** Initialized beam strengths, per-mount locks, healing caps and ray contacts. */
public final class CheckRepairBeams {
    static int kind,tick,failed,index;
    static DataInputStream in;
    static final Set<String> seen=new HashSet<>();
    static void diff(String key,Object rust,Object actual){
        failed++;
        if(seen.add(kind+"/"+key) && seen.size()<50)
            System.err.println(kind+"/"+index+" t="+tick+" "+key+" Rust="+rust+" JAR="+actual);
    }
    static void check(String key,float actual) throws IOException{
        float expected=in.readFloat();
        if(!(Math.abs(expected-actual)<=0.0003f))diff(key,expected,actual);
    }
    static void check(String key,boolean actual) throws IOException{
        boolean expected=in.readBoolean();
        if(actual!=expected)diff(key,expected,actual);
    }
    public static void main(String[] args) throws Exception{
        Version.init();
        CheckTerrain.init();
        Vars.world.resize(40,40).fill();
        int updates=0;
        var path=Path.of(args[0],"bullet-repair.bin");
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            in=stream;
            for(int id:new int[]{8,30,32,58,59,60}){
                kind=id;
                var u=Vars.content.unit(id).create(Team.sharded);
                u.set(128,128);u.id=42;u.add();
                Unit[] targets=new Unit[2];
                for(int i=0;i<2;i++){
                    var victim=UnitTypes.dagger.create(Team.sharded);
                    victim.id=43+i;victim.health=i==0?9:41;victim.add();
                    targets[i]=victim;
                }
                Time.clear();Time.time=240;Time.setInternalTime(240);
                Building[] walls=new Building[4];
                int idx=0;
                for(int[] entry:new int[][]{{20,16,216,1,260},{23,16,217,1,120},{16,21,216,1,80},{18,16,216,2,112}}){
                    var tile=Vars.world.tile(entry[0],entry[1]);
                    tile.setBlock(Vars.content.block(entry[2]),Team.get(entry[3]),0);
                    tile.build.health=entry[4];
                    if(idx==1){
                        tile.build.health+=1;
                        tile.build.damage(1);
                    }
                    walls[idx++]=tile.build;
                }
                for(tick=1;tick<=360;tick++){
                    Time.update();
                    for(var v:targets){
                        v.set(in.readFloat(),in.readFloat());
                        if(tick==142||tick==241)v.health=22;
                    }
                    if(id>=58){
                        u.x=tick>=165&&tick<=180?160:128;
                        if(tick==165)walls[0].health=110;
                    }
                    u.rotation=in.readFloat();
                    boolean shoot=in.readBoolean();
                    float x=in.readFloat(),y=in.readFloat();
                    Vars.state.teams.updateTeamStats();
                    Groups.unit.updatePhysics();
                    for(index=0;index<u.mounts.length;index++){
                        if(!(u.mounts[index] instanceof HealBeamMount m))continue;
                        if(m.weapon.controllable){
                            m.shoot=shoot;m.rotate=shoot;
                            m.aimX=x;m.aimY=y;
                        }
                        m.weapon.update(u,m);
                        check("shoot",m.shoot);check("rotate",m.rotate);
                        check("aimX",m.aimX);check("aimY",m.aimY);
                        check("reload",m.reload);check("retarget",m.retarget);
                        check("rotation",m.rotation);check("warmup",m.warmup);
                        check("strength",m.strength);
                        int expected=in.readInt(),actual=m.target==null ? -1 :
                            m.target instanceof Building b ? b.pos() : m.target.id();
                        if(expected!=actual)diff("lock",expected,actual);
                        if(m.weapon.controllable){
                            check("endX",m.lastEnd.x);check("endY",m.lastEnd.y);
                        }
                        updates++;
                    }
                    for(var v:targets)check("hp"+v.id,v.health);
                    for(var w:walls)check("wall"+w.pos(),w.health);
                }
                for(var w:walls)w.tile.setAir();
                Groups.isClearing=true;
                Groups.unit.clear();
                Groups.isClearing=false;
            }
            if(in.read()!=-1)throw new AssertionError("Trailing repair records");
        }
        if(failed!=0)throw new AssertionError("Repair differences="+failed);
        System.out.println("OK Repair beams build="+Version.buildString()+" updates="+updates);
    }
}
