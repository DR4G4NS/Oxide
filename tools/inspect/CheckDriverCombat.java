import arc.math.Mathf;
import arc.math.Rand;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.UnitTypes;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.distribution.MassDriver.MassDriverBuild;

/** Compare deliveries with actual unit contacts, defensive interception
 * and the loss of a receiver while a delivery is in flight. */
public final class CheckDriverCombat {
    static int mode,tick,bad,live,shots,impacts,received;
    static float scale;
    static final Set<String> shown=new HashSet<>();

    static void mismatch(String field,Object rust,Object jar) {
        bad++;
        if(shown.add(mode+"/"+field) && shown.size()<=50)
            System.err.println("driver "+mode+" scale="+scale+" tick="+tick+" "+field+" Oxide="+rust+" JAR="+jar);
    }

    static void same(String field,float rust,float jar){
        if(!(Math.abs(rust-jar)<=0.0006f))mismatch(field,rust,jar);
    }

    static void run(Path dir)throws Exception {
        var fire=MassDriverBuild.class.getDeclaredMethod("fire",MassDriverBuild.class);
        fire.setAccessible(true);
        var seeds=mindustry.entities.Lightning.class.getDeclaredField("lastSeed");
        seeds.setAccessible(true);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("driver-bolts.bin"))))){
            for(int i=0;i<39;i++){
                Groups.isClearing=true;
                Groups.unit.clear();
                Groups.bullet.clear();
                Groups.isClearing=false;
                Vars.world.resize(32,32).fill();
                Groups.resize(-48,-48,352,352);
                mode=in.readUnsignedByte();
                scale=in.readFloat();
                var from=(MassDriverBuild)CheckDrivers.place(5<<16|10,271);
                var to=(MassDriverBuild)CheckDrivers.place(27<<16|10,271);
                var wall=Vars.world.tile(10,10);
                wall.setBlock(Vars.content.block(216),Team.crux,0);
                wall.build.health=320;
                for(var item:Vars.content.items())from.items.add(item,in.readUnsignedByte());
                if(mode==7)to.items.add(Vars.content.item(2),227);
                if(scale>1)from.applyBoost(scale,10);
                if(scale<1)from.applySlowdown(scale,10);
                var u=(mode==2?UnitTypes.flare:UnitTypes.dagger).create(mode==3?Team.sharded:Team.crux);
                u.set(128,(mode>=1&&mode<=3||mode>=10)?80:120);
                u.id=43;
                u.add();
                u.updateLastPosition();
                u.shield=9;
                u.health=10000;
                Vars.state.rules.blockDamageMultiplier=1.25f;
                Vars.state.rules.damageExplosions=mode!=12;
                Vars.state.teams.updateTeamStats();
                Time.clear();Time.time=240;Time.setInternalTime(240);
                Time.delta=mode==9?8.5f:1f;
                seeds.setInt(null,0);
                Mathf.rand.setSeed(1111);
                fire.invoke(from,to);
                shots++;
                for(tick=1;tick<=300;tick++){
                    Time.update();
                    Groups.unit.updatePhysics();
                    if(tick==3){
                        var p=Groups.bullet.first();
                        switch(mode){
                            case 4 -> p.damage-=11;
                            case 5 -> p.remove();
                            case 6 -> p.absorb();
                            case 8 -> {
                                to.dead=true;
                                to.tile.setAir();
                                to=(MassDriverBuild)CheckDrivers.place(27<<16|10,271);
                            }
                        }
                    }
                    Groups.bullet.updatePhysics();
                    Groups.bullet.update();
                    Groups.bullet.collide();
                    same("health",in.readFloat(),u.health);
                    same("shield",in.readFloat(),u.shield);
                    same("wall",in.readFloat(),wall.build.health);
                    same("reload",in.readFloat(),to.reloadCounter);
                    for(int item:new int[]{0,1,2,12,14})
                        same("stock"+item,in.readInt(),to.items.get(item));
                    var p=Groups.bullet.find(b->b.type.id==112);
                    boolean active=in.readBoolean();
                    if(active!=(p!=null))mismatch("in flight",active,p!=null);
                    if(active){
                        for(String field:new String[]{"x","y","age","vx","vy","damage","lifetime"}){
                            float value=in.readFloat();
                            if(p!=null)same(field,value,switch(field){
                                case "x" -> p.x;
                                case "y" -> p.y;
                                case "age" -> p.time;
                                case "vx" -> p.vel.x;
                                case "vy" -> p.vel.y;
                                case "damage" -> p.damage;
                                default -> p.lifetime;
                            });
                        }
                    }
                    if(p!=null)live++;
                    same("projectiles",in.readInt(),Groups.bullet.size());
                    long rust=in.readLong(),next=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong();
                    if(next!=rust)mismatch("RNG",rust,next);
                }
                // Resizing a world to the same dimensions reuses its fire map.
                for(var cell:Vars.world.tiles) {
                    if(mindustry.entities.Fires.get(cell)!=null)mindustry.entities.Fires.remove(cell);
                }
                if(u.health<10000)impacts++;
                if(to.reloadCounter==1f)received++;
            }
            if(in.read()!=-1)throw new AssertionError("trailing driver combat data");
        }
        if(bad>0)throw new AssertionError("Driver combat differences="+bad);
        System.out.println("OK driver combat shots="+shots+" samples="+(shots*300)+" live="+live+" arrivals="+received+" impacts="+impacts);
    }
}
