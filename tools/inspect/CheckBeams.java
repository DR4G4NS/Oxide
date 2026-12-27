import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.entities.bullet.*;
import mindustry.entities.Fires;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.content.UnitTypes;
import mindustry.world.Tile;

/** Fire registered bullet types against real teams, shielded units and fresh walls. */
public final class CheckBeams {
    static int kind,block,tick,failed;
    static float angle;
    static DataInputStream in;
    static Set<String> seen=new HashSet<>();
    static void mismatch(String field,Object rust,Object actual){
        failed++;
        if(seen.add(kind+"/"+block+"/"+field) && seen.size()<50)
            System.err.println(kind+" @"+angle+" wall="+block+" t="+tick+" "+field+" Rust="+rust+" JAR="+actual);
    }
    static void check(String key,float actual) throws IOException {
        float value=in.readFloat();
        if(!(Math.abs(value-actual)<=0.0005f))mismatch(key,value,actual);
    }
    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        int cases=0,frames=0;
        Tile previous=null;
        var path=Path.of(args[0],"bullet-beams-"+Version.buildString()+".bin");
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            in=stream;
            for(;cases<952;cases++){
                Time.clear();
                Time.time=240;Time.setInternalTime(240);
                Groups.isClearing=true;
                Groups.unit.clear();
                Groups.bullet.clear();
                Groups.isClearing=false;
                if(previous!=null)previous.setAir();
                kind=in.readShort();
                angle=in.readFloat();
                block=in.readShort();
                var type=Vars.content.bullet(kind);
                var cell=Vars.world.tile(in.readInt());
                cell.setBlock(Vars.content.block(block),Team.get(in.readUnsignedByte()),0);
                cell.build.health=in.readFloat();
                previous=cell;
                var owner=UnitTypes.dagger.create(Team.crux);
                owner.set(128,128);
                owner.add();
                owner.health=12;
                owner.updateLastPosition();
                var victims=new Unit[4];
                for(int j=0;j<4;j++){
                    var u=UnitTypes.dagger.create(Team.sharded);
                    u.set(in.readFloat(),in.readFloat());
                    u.add();
                    u.health=in.readFloat();
                    u.shield=2;
                    u.updateLastPosition();
                    victims[j]=u;
                }
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                Mathf.rand.setSeed(1111);
                var b=type.create(owner,Team.crux,128,128,angle);
                int duration=type instanceof ContinuousBulletType ? (int)type.lifetime : 0;
                for(tick=0;tick<=duration;tick++){
                    frames++;
                    if(tick>0){
                        Groups.bullet.updatePhysics();
                        Groups.bullet.update();
                        Groups.bullet.collide();
                        Time.update();
                    }
                    boolean live=in.readBoolean();
                    if(live!=b.isAdded())mismatch("live",live,b.isAdded());
                    if(live){
                        check("damage",b.damage);
                        check("reach",b.fdata);
                    }
                    check("wall",cell.build==null ? 0 : cell.build.health);
                    check("owner",owner.health);
                    for(int j=0;j<4;j++){
                        var u=victims[j];
                        boolean alive=in.readBoolean();
                        if(alive!=(u.health>0))mismatch("survival"+j,alive,u.health);
                        if(!alive)continue;
                        check("hp"+j,u.health);
                        check("shield"+j,u.shield);
                        check("vx"+j,u.vel.x);
                        check("vy"+j,u.vel.y);
                        check("state"+j,u.getDuration(type.status));
                    }
                }
                int count=in.readInt();
                var fires=new TreeMap<Integer,Fire>();
                for(var tile:Vars.world.tiles){
                    var f=Fires.get(tile);
                    if(f!=null){
                        fires.put(tile.pos(),f);
                        Fires.remove(tile);
                    }
                }
                if(count!=fires.size())mismatch("fire count",count,fires.size());
                for(int i=0;i<count;i++){
                    int pos=in.readInt();
                    var f=fires.get(pos);
                    if(f==null){
                        mismatch("fire position",pos,fires.keySet());
                        in.skipNBytes(12);
                        continue;
                    }
                    check("damage timer",(float)arc.util.Reflect.get(f,"damageTimer"));
                    check("fireball timer",(float)arc.util.Reflect.get(f,"fireballTimer"));
                    check("spread timer",(float)arc.util.Reflect.get(f,"spreadTimer"));
                }
                long rng=in.readLong(),actual=Mathf.rand.nextLong();
                if(rng!=actual)mismatch("rng",rng,actual);
            }
            if(in.read()!=-1)throw new AssertionError("Unexpected trailing beam records");
        }
        if(failed!=0)throw new AssertionError("Beam differences="+failed);
        System.out.println("OK Beam impacts build="+Version.buildString()+" cases="+cases+" frames="+frames);
    }
}
