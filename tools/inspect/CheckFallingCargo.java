import arc.Core;
import arc.Events;
import arc.math.*;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.entities.units.AIController;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.defense.ForceProjector.ForceBuild;
import mindustry.world.blocks.payloads.BuildPayload;

/** Interleave cargo falls with Time.run. The second series lets the
 * defender run the stock AIController, velocity and status passes. */
public final class CheckFallingCargo {
    static int cases,ticks,bodies,hurt,blocked,shots,errors;
    static String label;
    static final Set<String> seen=new HashSet<>();
    static void same(String field,float rust,float actual){
        if(Float.floatToIntBits(rust)!=Float.floatToIntBits(actual)&&seen.add(field)&&++errors<=50){
            System.err.printf("%s %s Rust=%s JAR=%s%n",label,field,rust,actual);
        }
    }
    static final class Defender extends AIController {
        final arc.math.geom.Vec2 waypoint=new arc.math.geom.Vec2();
        @Override public void updateUnit(){moveTo(waypoint,0f,30f,false,null,false);}
    }
    static int moving;
    static void scenario(DataInputStream in)throws Exception{
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        Groups.clear();
        Vars.world.resize(40,40).fill();
        for(int x=0;x<40;x++)for(int y=0;y<40;y++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Vars.emptyTile=Vars.world.tile(0,0);
        Events.fire(new EventType.WorldLoadEvent());
        Groups.resize(-250,-250,820,820);
        int cohort=in.readUnsignedByte();
        boolean shield=in.readBoolean();
        Vars.state.rules.unitPayloadsExplode=in.readBoolean();
        Vars.state.rules.damageExplosions=in.readBoolean();
        Vars.state.rules.unitCrashDamageMultiplier=in.readFloat();
        ForceBuild field=null;
        if(shield){
            var tile=Vars.world.tile(10,20);
            tile.setBlock(Vars.content.block(249),Team.crux,0);
            Vars.indexer.addIndex(tile);
            field=(ForceBuild)tile.build;
            field.broken=false;
            field.radscl=field.warmup=1f;
        }
        var target=Vars.content.unit(0).create(Team.crux);
        target.health=8000f;
        target.set(in.readFloat(),in.readFloat());
        var driver=new Defender();
        if(cohort==0)target.add();
        var sources=new Unit[cohort==0?2:1];
        for(int i=0;i<sources.length;i++){
            var u=sources[i]=Vars.content.unit(23).create(Team.sharded);
            u.controller(new AIController(){@Override public void updateUnit(){}});
            u.set(in.readFloat(),160f);
            u.elevation=in.readFloat();
            u.stack.set(Vars.content.item(in.readShort()),26);
            var cargo=new BuildPayload(Vars.content.block(in.readShort()),u.team);
            float level=in.readFloat();
            if(cohort==1||cohort==0&&i==0)cargo.build.power.status=level;
            else cargo.build.items.add(Vars.content.item(14),20);
            cargo.set(u.x,u.y,0f);
            ((Payloadc)u).payloads().add(cargo);
            u.add();
        }
        if(cohort!=0){
            target.controller(driver);
            target.add();
            target.updateLastPosition();
        }
        Vars.state.teams.updateTeamStats();
        Mathf.rand.setSeed(7736);
        for(var u:sources)u.kill();
        seen.clear();
        for(int tick=1;tick<=96;tick++){
            label="cargo="+cases+" tick="+tick;
            Time.delta=in.readFloat();
            Vars.state.updateId++;
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            Time.update();
            if(cohort==0){
                for(var u:sources)if(u.isAdded())u.update();
            }else{
                driver.waypoint.set(in.readFloat(),in.readFloat());
                int status=in.readUnsignedByte();
                if(status!=0)target.apply(Vars.content.statusEffects().get(status),36);
                Groups.unit.update();
                same("defender x",in.readFloat(),target.x);
                same("defender y",in.readFloat(),target.y);
                same("speed",in.readFloat(),target.speedMultiplier);
                same("health multiplier",in.readFloat(),target.healthMultiplier);
                same("reload",in.readFloat(),target.reloadMultiplier);
                moving++;
            }
            int remaining=in.readUnsignedByte();
            var survivors=Arrays.stream(sources).filter(Unit::isAdded).toList();
            same("count",remaining,survivors.size());
            for(int i=0;i<remaining;i++){
                if(i>=survivors.size()){
                    in.skipNBytes(20);
                    continue;
                }
                var u=survivors.get(i);
                same("x",in.readFloat(),u.x);
                same("y",in.readFloat(),u.y);
                same("vx",in.readFloat(),u.vel.x);
                same("vy",in.readFloat(),u.vel.y);
                same("health",in.readFloat(),u.health);
                bodies++;
            }
            long rust=in.readLong(),jar=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong();
            if(rust!=jar)same("random",1,0);
            same("target",in.readFloat(),target.health);
            same("push x",in.readFloat(),target.vel.x);
            same("push y",in.readFloat(),target.vel.y);
            if(target.health<8000f)hurt++;
            if(shield){
                same("shield",in.readFloat(),field.buildup);
                if(field.buildup>0f)blocked++;
            }
            int count=in.readInt();
            same("projectiles",count,Groups.bullet.size());
            for(int i=in.readInt();i<count;i++){
                if(i>=Groups.bullet.size()){
                    in.skipNBytes(18);
                    continue;
                }
                var p=Groups.bullet.index(i);
                same("type",in.readShort(),p.type.id);
                same("damage",in.readFloat(),p.damage);
                same("lifetime",in.readFloat(),p.lifetime);
                same("origin x",in.readFloat(),p.x);
                same("origin y",in.readFloat(),p.y);
                shots++;
            }
            ticks++;
        }
        cases++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Core.app=new arc.mock.MockApplication();
        Core.graphics=new arc.mock.MockGraphics();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"falling-cargo-"+Version.buildString()+".bin"))))){
            while(in.available()>0)scenario(in);
        }
        if(errors!=0)throw new AssertionError("falling cargo mismatches "+errors);
        System.out.printf("OK falling cargo build=%s cases=%d ticks=%d bodies=%d hurt=%d blocked=%d shots=%d moving=%d%n",
            Version.buildString(),cases,ticks,bodies,hurt,blocked,shots,moving);
    }
}
