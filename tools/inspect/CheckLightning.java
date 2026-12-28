import arc.graphics.Color;
import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.entities.Lightning;
import mindustry.game.Team;
import mindustry.gen.*;

/** Observe the actual segments and collisions after each team-tree rebuild. */
public final class CheckLightning {
    static int trial, segments, impacts, ticks, bad;
    static final Map<String,Integer> errors = new TreeMap<>();
    static void check(String field, float value, float actual) {
        if(Math.abs(value-actual)<=0.0001f) return;
        errors.merge(field,1,Integer::sum);
        if(++bad<=12)System.err.println("trial="+trial+" "+field+" Rust="+value+" JAR="+actual);
    }

    static void run(DataInputStream in, java.lang.reflect.Field seed)throws Exception {
        int kind=in.readShort();
        float origin=in.readFloat();
        Unit[] units = new Unit[in.readUnsignedByte()];
        Groups.clear();
        Time.clear();
        Time.time=240;
        Time.setInternalTime(240);
        Time.delta=1;
        for(int j=0;j<units.length;j++){
            int id=in.readInt();
            Unit u=Vars.content.unit(in.readShort()).create(Team.get(in.readUnsignedByte()));
            u.id=id;
            u.set(in.readFloat(),in.readFloat());
            u.elevation=in.readFloat();
            u.add();
            u.updateLastPosition();
            u.health=1000;
            u.shield=5;
            units[j]=u;
        }
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        for(Unit u:units)u.x=in.readFloat();
        seed.setInt(null,0);
        Mathf.rand.setSeed(317);
        if(kind==0){
            Lightning.create(Team.sharded,Color.white,16,origin,origin,43,24);
        }else{
            Bullet parent=Bullet.create();
            parent.type=Vars.content.bullet(kind);
            parent.team=Team.sharded;
            Lightning.create(parent,Color.white,16,origin,origin,43,24);
        }
        if(Groups.bullet.size()!=12)throw new AssertionError("segments="+Groups.bullet.size());
        for(Bullet b:Groups.bullet){
            check("type",in.readShort(),b.type.id);
            check("x",in.readFloat(),b.x);
            check("y",in.readFloat(),b.y);
            check("damage",in.readFloat(),b.damage);
            segments++;
        }
        for(int t=1;t<=5;t++){
            Time.update();
            if(t>1){
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
            }
            Groups.bullet.updatePhysics();
            Groups.bullet.update();
            Groups.bullet.collide();
            for(Unit u:units){
                check("shield",in.readFloat(),u.shield);
                check("hp",in.readFloat(),u.health);
                if(t==5 && u.health<1000)impacts++;
            }
            check("live",in.readInt(),Groups.bullet.size());
            ticks++;
        }
    }

    public static void main(String[] args)throws Exception {
        Version.init();
        CheckTerrain.init();
        Vars.world.resize(40,40).fill();
        arc.Events.fire(new mindustry.game.EventType.WorldLoadEvent());
        Groups.resize(-48,-48,416,416);
        Vars.state.rules.unitCap=1000;
        var seed=Lightning.class.getDeclaredField("lastSeed");
        seed.setAccessible(true);
        var path=Path.of(args[0],"lightning-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            while(in.available()>0){
                run(in,seed);
                ++trial;
            }
        }
        if(bad!=0)throw new AssertionError("mismatches="+bad+" "+errors+" damaged="+impacts);
        System.out.println("OK lightning build="+Version.buildString()+" cases="+trial+
            " segments="+segments+" ticks="+ticks+" damaged="+impacts);
    }
}
