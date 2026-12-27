import arc.math.*;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.defense.ForceProjector.ForceBuild;

/** Follow each live bullet through physics, overlapping shields and despawn. */
public final class CheckCrossfire {
    static int cases,ticks,shots,absorbed,frames,broken;
    static void same(String field,float rust,float actual){
        CheckForce.same(field,rust,actual);
    }
    static void scenario(DataInputStream in)throws Exception{
        Groups.clear();
        Vars.world.resize(40,40).fill();
        Groups.resize(-250,-250,820,820);
        Time.time=0;
        Time.setInternalTime(0);
        Team.sharded.rules().cheat=false;
        var shields=new ForceBuild[]{CheckForce.place((12<<16)|20),CheckForce.place((28<<16)|20)};
        for(var b:shields)if(in.readBoolean())b.handleItem(b,Vars.content.item(11));
        var live=new HashMap<Integer,Bullet>();
        Mathf.rand.setSeed(173);
        CheckForce.seen.clear();
        for(int tick=1;tick<=720;tick++){
            CheckForce.label="case="+cases+" tick="+tick;
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            Vars.state.updateId++;
            for(var b:shields)b.power.status=in.readFloat();
            for(int i=in.readUnsignedByte();i>0;i--){
                int id=in.readInt();
                var type=Vars.content.bullet(in.readShort());
                var team=Team.get(in.readUnsignedByte());
                float x=in.readFloat(),y=in.readFloat(),angle=in.readFloat(),damage=in.readFloat(),vel=in.readFloat();
                var b=type.create(null,team,x,y,angle,damage,vel,1f,null);
                if(b==null||live.put(id,b)!=null)throw new AssertionError("launch "+id);
                shots++;
            }
            Groups.bullet.updatePhysics();
            int before=Groups.bullet.size();
            for(var b:shields)b.update();
            absorbed+=before-Groups.bullet.size();
            same("deflections",in.readInt(),Groups.bullet.size());
            Groups.bullet.update();
            Groups.bullet.collide();
            live.values().removeIf(b->!b.isAdded());
            int count=in.readInt();
            same("live",count,Groups.bullet.size());
            for(int i=0;i<count;i++){
                int id=in.readInt();
                var p=live.get(id);
                if(p==null){
                    CheckForce.mismatch("missing",id,"removed");
                    in.skipNBytes(24);
                    continue;
                }
                if(i<Groups.bullet.size() && Groups.bullet.index(i)!=p)CheckForce.mismatch("order",id,Groups.bullet.index(i).id);
                same("x",in.readFloat(),p.x);
                same("y",in.readFloat(),p.y);
                same("vx",in.readFloat(),p.vel.x);
                same("vy",in.readFloat(),p.vel.y);
                same("time",in.readFloat(),p.time);
                same("lifetime",in.readFloat(),p.lifetime);
                frames++;
            }
            for(var b:shields){
                if(in.readBoolean()!=b.broken)CheckForce.mismatch("broken",!b.broken,b.broken);
                if(b.broken)broken++;
                same("health",in.readFloat(),b.health);
                same("heat",in.readFloat(),b.buildup);
                same("radius",in.readFloat(),b.realRadius());
            }
            long rust=in.readLong(),actual=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong();
            if(rust!=actual)CheckForce.mismatch("random",rust,actual);
            ticks++;
        }
        if(!live.isEmpty())throw new AssertionError("bullets after simulation");
        cases++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"crossfire.bin"))))){
            while(in.available()>0)scenario(in);
        }
        if(CheckForce.errors!=0)throw new AssertionError("crossfire mismatches "+CheckForce.errors);
        System.out.printf("OK crossfire build=%s cases=%d ticks=%d shots=%d absorbed=%d frames=%d broken=%d%n",
            Version.buildString(),cases,ticks,shots,absorbed,frames,broken);
    }
}
