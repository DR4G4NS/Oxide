import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.entities.Damage;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;

/** Compare UnitDeath to UnitDestroy, updating falling bodies and colliding
 * live bullets each frame with the same inputs as the Rust server. */
public final class CheckWrecks {
    static int cases,ticks,shots,blasts,early,errors;
    static String label;
    static boolean failed;
    static final Set<Integer> kinds=new HashSet<>();
    static void same(String key,float rust,float actual){
        if(Float.floatToIntBits(rust)!=Float.floatToIntBits(actual)&&!failed){
            if(++errors<60)System.err.println(label+" "+key+" Rust="+rust+" JAR="+actual);
            failed=true;
        }
    }
    static void scenario(DataInputStream in)throws Exception{
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        Groups.clear();
        Vars.world.resize(40,40).fill();
        Groups.resize(-250,-250,820,820);
        int kind=in.readShort(),mode=in.readUnsignedByte();
        kinds.add(kind);
        failed=false;
        Vars.state.rules.unitHealthMultiplier=in.readFloat();
        Vars.state.rules.unitCrashDamageMultiplier=0f;
        var u=Vars.content.unit(kind).create(Team.sharded);
        u.controller(new AIController(){@Override public void updateUnit(){}});
        u.shield=0f;
        u.set(160f,160f);
        u.elevation=1f;
        u.vel.set(in.readFloat(),in.readFloat());
        if(kind==62 && mode!=0){
            var tile=Vars.world.tile(6,6);
            tile.setBlock(Vars.content.block(393),Team.sharded,0);
            ((BuildingTetherc)u).building(tile.build);
        }
        u.add();
        Vars.state.teams.updateTeamStats();
        Mathf.rand.setSeed(311);
        u.damage(in.readFloat());
        if(!u.dead||!u.isAdded())throw new AssertionError("death "+u);
        float elapsed=0;
        for(int tick=1;tick<=128;tick++){
            label=u.type+" mode="+mode+" tick="+tick;
            Time.delta=in.readFloat();
            elapsed+=Time.delta;
            Time.time=elapsed;
            Time.setInternalTime(elapsed);
            Vars.state.updateId++;
            for(int i=in.readUnsignedByte();i>0;i--){
                var team=Team.get(in.readUnsignedByte());
                float x=in.readFloat(),y=in.readFloat(),damage=in.readFloat();
                Vars.content.bullet(6).create(null,team,x,y,0f,damage,1f,1f,null);
                shots++;
            }
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            Groups.bullet.updatePhysics();
            if(u.isAdded())u.update();
            if(in.readBoolean()){
                Damage.damage(Team.crux,in.readFloat(),in.readFloat(),24f,in.readFloat(),false,true,false);
                blasts++;
            }
            Groups.bullet.update();
            Groups.bullet.collide();
            same("shots",in.readInt(),Groups.bullet.size());
            boolean falling=in.readBoolean();
            same("fall",falling?1:0,u.isAdded()?1:0);
            ticks++;
            if(!falling){
                if(elapsed<54f)early++;
                break;
            }
            same("x",in.readFloat(),u.x);
            same("y",in.readFloat(),u.y);
            same("vx",in.readFloat(),u.vel.x);
            same("vy",in.readFloat(),u.vel.y);
            same("elevation",in.readFloat(),u.elevation);
            same("health",in.readFloat(),u.health);
        }
        cases++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"wrecks-"+Version.buildString()+".bin"))))){
            while(in.available()>0)scenario(in);
        }
        if(errors!=0)throw new AssertionError("wreck differences in "+errors+" cases");
        System.out.printf("OK wrecks build=%s types=%d cases=%d ticks=%d shots=%d blasts=%d early=%d%n",
            Version.buildString(),kinds.size(),cases,ticks,shots,blasts,early);
    }
}
