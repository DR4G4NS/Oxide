import arc.math.*;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.lang.reflect.Field;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.entities.abilities.ForceFieldAbility;
import mindustry.entities.abilities.ShieldArcAbility;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.defense.ForceProjector.ForceBuild;
import mindustry.world.blocks.defense.turrets.PointDefenseTurret.PointDefenseBuild;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;

/** Index projectiles once per tick, then exercise two moving shields,
 * a projector, Duo and Segment before advancing and colliding the group. */
public final class CheckMixedDefense {
    static int cases,ticks,shots,units,fields,launches,locks,hits,frames,reflected;
    static Field radius,width;

    static void same(String what,float rust,float jar){
        CheckForce.same(what,rust,jar);
    }
    static void values(DataInputStream in,String key,float... values)throws IOException{
        int index=0;
        for(float v:values)same(key+" "+index++,in.readFloat(),v);
    }
    static void changes(DataInputStream in)throws Exception{
        for(int n=in.readUnsignedByte();n>0;n--){
            var tile=Vars.world.tile(in.readInt());
            var block=Vars.content.block(in.readShort());
            tile.setAir();
            tile.setBlock(block,Team.get(in.readUnsignedByte()),0);
            tile.build.updateProximity();
            if(tile.build instanceof TurretBuild)tile.build.placed();
            tile.build.health=50000f;
            fields++;
        }
    }
    static int aim(TurretBuild duo){
        if(duo==null)return 0;
        var copper=Vars.content.item(0);
        while(duo.acceptItem(duo,copper))duo.handleItem(duo,copper);
        duo.targetPos.set(163f,160f);
        duo.logicShooting=true;
        duo.logicControlTime=120;
        return duo.totalShots;
    }
    static void run(DataInputStream in, boolean replace)throws Exception{
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        Groups.clear();
        Vars.world.resize(40,40).fill();
        Groups.resize(-250,-250,820,820);
        Team.sharded.rules().cheat=Team.crux.rules().cheat=false;
        Vars.state.rules.unitHealthMultiplier=in.readFloat();
        if(replace){
            changes(in);
        }else{
            var field=CheckForce.place((20<<16)|13);
            var left=Vars.world.tile(8,20);
            left.setBlock(Vars.content.block(349),Team.crux,0);
            var duo=(TurretBuild)left.build;
            duo.placed();
            var right=Vars.world.tile(19,31);
            right.setBlock(Vars.content.block(359),Team.sharded,0);
            duo.health=right.build.health=field.health=50000f;
        }
        var owners=new Unit[2];
        for(int i=0;i<owners.length;i++){
            var u=owners[i]=Vars.content.unit(in.readShort()).create(Team.sharded);
            u.set(128f,128f);
            u.shield=in.readFloat();
            u.health=50000f;
            u.add();
        }
        CheckForce.seen.clear();
        Mathf.rand.setSeed(123);
        for(int tick=1;tick<=720;tick++){
            CheckForce.label=(replace?"replace=":"mixed=")+cases+" tick="+tick;
            if(replace)changes(in);
            var field=(ForceBuild)Vars.world.tile(20,13).build;
            var duo=(TurretBuild)Vars.world.tile(8,20).build;
            var segment=(PointDefenseBuild)Vars.world.tile(19,31).build;
            var late=(TurretBuild)Vars.world.tile(10,26).build;
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            Vars.state.updateId++;
            field.power.status=in.readFloat();
            segment.power.status=in.readFloat();
            for(var u:owners){
                u.set(in.readFloat(),in.readFloat());
                u.rotation=in.readFloat();
                u.updateLastPosition();
            }
            for(int i=in.readUnsignedByte();i>0;i--){
                var b=Vars.content.bullet(in.readShort());
                var team=Team.get(in.readUnsignedByte());
                var added=b.create(null,team,in.readFloat(),in.readFloat(),in.readFloat(),in.readFloat(),1f,1f,null);
                if(added==null)throw new AssertionError("missing incoming round");
                shots++;
            }
            Vars.state.teams.updateTeamStats();
            Groups.bullet.updatePhysics();
            Groups.unit.updatePhysics();
            int before=Groups.bullet.size();
            for(var u:owners)u.abilities[0].update(u);
            units+=before-Groups.bullet.size();
            same("after units",in.readInt(),Groups.bullet.size());
            float reload=segment.reloadCounter;
            int old=aim(duo)+aim(late);
            if(replace){
                Groups.build.update();
                for(var b:new Building[]{duo,segment,field,Vars.world.tile(2,37).build,late}){
                    if(b!=null)same(b.block.name+" group",in.readInt(),Groups.build.rawSeq().indexOf(b,true));
                }
            }else{
                before=Groups.bullet.size();
                field.update();
                fields+=before-Groups.bullet.size();
                same("after field",in.readInt(),Groups.bullet.size());
                duo.update();
                segment.update();
            }
            launches+=duo.totalShots+(late==null?0:late.totalShots)-old;
            values(in,"duo",duo.rotation,duo.reloadCounter,duo.efficiency,duo.potentialEfficiency);
            same("launches",in.readInt(),duo.totalShots);
            values(in,"segment",segment.rotation,segment.reloadCounter,segment.efficiency,segment.potentialEfficiency);
            int lock=Groups.bullet.rawSeq().indexOf(segment.target,true);
            same("lock",in.readInt(),lock);
            if(lock>=0)locks++;
            if(reload>0f&&segment.reloadCounter==0f)hits++;
            if(late!=null){
                values(in,"late",late.rotation,late.reloadCounter,late.efficiency,late.potentialEfficiency);
                same("late shots",in.readInt(),late.totalShots);
            }
            Groups.bullet.update();
            Groups.bullet.collide();
            int count=in.readInt();
            same("count",count,Groups.bullet.size());
            for(int i=0;i<count;i++){
                if(i>=Groups.bullet.size()){
                    in.skipNBytes(27);
                    continue;
                }
                var p=Groups.bullet.index(i);
                same("kind",in.readShort(),p.type.id);
                same("team",in.readUnsignedByte(),p.team.id);
                values(in,"motion",p.x,p.y,p.vel.x,p.vel.y,p.time,p.damage);
                if(p.team==Team.sharded && p.owner instanceof Unit)reflected++;
                frames++;
            }
            for(int i=0;i<owners.length;i++){
                var u=owners[i];
                var shield=u.abilities[0];
                float r=(shield instanceof ShieldArcAbility?width:radius).getFloat(shield);
                values(in,"owner "+i,u.health,u.shield,shield.data,r);
            }
            same("broken",in.readBoolean()?1:0,field.broken?1:0);
            values(in,"projector",field.buildup,field.realRadius());
            values(in,"build health",duo.health,segment.health,field.health);
            if(late!=null)same("late health",in.readFloat(),late.health);
            if(in.readLong()!=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong())same("random",1,0);
            ticks++;
        }
        cases++;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        radius=ForceFieldAbility.class.getDeclaredField("radiusScale");
        width=ShieldArcAbility.class.getDeclaredField("widthScale");
        radius.setAccessible(true);
        width.setAccessible(true);
        var file=Path.of(args[0],"mixed-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
            for(int i=0;i<8;i++)run(in,false);
            if(in.read()!=-1)throw new AssertionError("trailing data");
        }
        if(CheckForce.errors!=0)throw new AssertionError("mixed defense mismatches "+CheckForce.errors);
        String base=String.format("OK mixed defense build=%s cases=%d ticks=%d shots=%d units=%d fields=%d launches=%d locks=%d hits=%d frames=%d reflected=%d",
            Version.buildString(),cases,ticks,shots,units,fields,launches,locks,hits,frames,reflected);
        cases=ticks=shots=units=fields=launches=locks=hits=frames=reflected=0;
        var changed=Path.of(args[0],"replaced-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(changed)))){
            for(int i=0;i<8;i++)run(in,true);
            if(in.read()!=-1)throw new AssertionError("trailing replacement data");
        }
        if(CheckForce.errors!=0)throw new AssertionError("replacement mismatches "+CheckForce.errors);
        System.out.printf("%s replaced=%d ticks=%d shots=%d units=%d builds=%d launches=%d locks=%d hits=%d frames=%d reflected=%d%n",
            base,cases,ticks,shots,units,fields,launches,locks,hits,frames,reflected);
    }
}
