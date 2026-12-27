import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.UnitTypes;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;

/** Run destroy(), then the bullet group, with and without a wall and a ground target. */
public final class CheckDeathWeapons {
    static int failures;
    static String label;
    static int kind;
    static Set<String> seen=new TreeSet<>();
    static void compare(String field, float expected, float actual, float tolerance) {
        if(Float.isFinite(expected) && Float.isFinite(actual) && Math.abs(expected-actual)<=tolerance) return;
        failures++;
        if(seen.add(kind+" "+field) && seen.size()<60)
            System.err.println(label+" "+field+" Rust="+expected+" JAR="+actual);
    }
    static void body(DataInputStream in, String[] names, float... values) throws IOException {
        for(int i=0;i<names.length;i++){
            float value=in.readFloat();
            if(i<values.length) compare(names[i],value,values[i],0.0008f);
        }
    }
    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        var tile=Vars.world.tile(14,10);
        var order=Comparator.comparingInt((Bullet b)->b.type.id).thenComparingDouble(b->b.x).thenComparingDouble(b->b.y);
        var fields=new String[]{"x","y","vx","vy","age","life","damage"};
        var unitFields=new String[]{"splitX","splitY","rotation","speedX","speedY"};
        int cases=0,shots=0,splits=0;
        try(var in=new DataInputStream(Files.newInputStream(Path.of(args[0],"bullet-death-weapons.bin")))){
            for(;cases<120;cases++){
                kind=in.readShort();
                long seed=in.readLong();
                float rotation=in.readFloat();
                int mode=in.readByte();
                Time.clear();
                Time.time=240f;
                Time.setInternalTime(240);
                Groups.isClearing=true;
                Groups.unit.clear();
                Groups.bullet.clear();
                Groups.isClearing=false;
                tile.setAir();
                if(mode!=0){
                    tile.setBlock(Vars.content.block(216),Team.sharded,0);
                    tile.build.health=5000;
                }
                var source=Vars.content.unit(kind).create(Team.crux);
                source.set(96,80);
                source.rotation=rotation;
                source.add();
                source.updateLastPosition();
                var u=UnitTypes.dagger.create(Team.sharded);
                if(mode!=1){
                    u.set(112,80);
                    u.add();
                    u.health=5000;
                    u.updateLastPosition();
                }
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                Mathf.rand.setSeed(seed);
                source.destroy();
                for(int t=0;t<=26;t++){
                    label="unit="+kind+" seed="+seed+" mode="+mode+" tick="+t;
                    if(t>0){
                        Groups.bullet.updatePhysics();
                        Groups.bullet.update();
                        Groups.bullet.collide();
                        Time.update();
                    }
                    compare("health",in.readFloat(),mode==1 ? 0 : u.health,0.002f);
                    compare("impulseX",in.readFloat(),u.vel.x,0.00001f);
                    compare("impulseY",in.readFloat(),u.vel.y,0.00001f);
                    compare("wall",in.readFloat(),mode==0 ? 0 : tile.build.health,0.002f);
                    var bullets=new ArrayList<Bullet>();
                    for(var b:Groups.bullet) bullets.add(b);
                    bullets.sort(order);
                    int count=in.readUnsignedShort();
                    compare("count",count,bullets.size(),0);
                    shots+=count;
                    for(int j=0;j<count;j++){
                        int type=in.readShort();
                        if(j>=bullets.size()) { body(in,fields); continue; }
                        var b=bullets.get(j);
                        compare("type",type,b.type.id,0);
                        body(in,fields,b.x,b.y,b.vel.x,b.vel.y,b.time,b.lifetime,b.damage);
                    }
                    var units=new ArrayList<Unit>();
                    for(var unit:Groups.unit) if(unit.type.id==68) units.add(unit);
                    units.sort(Comparator.comparingDouble(b->b.rotation));
                    int n=in.readUnsignedByte();
                    compare("splits",n,units.size(),0);
                    splits+=n;
                    for(int j=0;j<n;j++){
                        if(j>=units.size()) { body(in,unitFields); continue; }
                        var e=units.get(j);
                        body(in,unitFields,e.x,e.y,e.rotation,e.vel.x,e.vel.y);
                    }
                }
                if(in.readLong()!=Mathf.rand.nextLong())compare("RNG",1,0,0);
            }
            if(in.read()!=-1) throw new AssertionError("Trailing cases");
        }
        System.out.println("Death weapons cases="+cases+" body samples="+shots+" split samples="+splits);
        if(failures!=0) throw new AssertionError("Death weapon differences="+failures);
        System.out.println("OK Death weapons build="+Version.buildString());
    }
}
