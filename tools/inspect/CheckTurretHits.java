import arc.math.Mathf;
import arc.math.Rand;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.content.UnitTypes;
import mindustry.world.blocks.defense.turrets.*;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;
import mindustry.world.blocks.defense.turrets.ContinuousTurret.ContinuousTurretBuild;

/** Exercise real autonomous targeting, BulletComp updates and collisions. */
public final class CheckTurretHits {
    static int block,ammo,tick,failed,shots,hits,bodies;
    static DataInputStream in;
    static final Set<String> seen=new LinkedHashSet<>();
    static void same(String key,float expected,float actual){
        if(Math.abs(expected-actual)<=0.0006f)return;
        ++failed;
        if(seen.add(ammo+"/"+key)&&seen.size()<110)
            System.err.println(block+"/"+ammo+" tick="+tick+" "+key+" Rust="+expected+" JAR="+actual);
    }
    static void check(String key,float actual) throws IOException{same(key,in.readFloat(),actual);}
    static void refill(TurretBuild t,int id){
        if(id<0)return;
        var l=Vars.content.liquid(id);
        float amount=t.block.liquidCapacity-t.liquids.get(l);
        if(amount>0)t.liquids.add(l,amount);
    }
    static void run() throws Exception{
        block=in.readShort();
        int item=in.readShort(),liquid=in.readShort();
        ammo=in.readShort();
        int fuel=in.readShort();
        var tile=Vars.world.tile(16,16);
        var b=(Turret)Vars.content.block(block);
        tile.setBlock(b,Team.sharded,0);
        var t=(TurretBuild)tile.build;
        t.placed();
        t.health=320;
        var u=(b.targetGround?UnitTypes.dagger:UnitTypes.flare).create(Team.crux);
        u.set(t.x+40,t.y);u.id=43;u.add();u.updateLastPosition();
        u.health=100000;u.shield=9;
        Time.clear();Time.time=240;Time.setInternalTime(240);
        Mathf.rand.setSeed(1111);
        var bolt = mindustry.entities.Lightning.class.getDeclaredField("lastSeed");
        bolt.setAccessible(true);
        bolt.setInt(null,0);
        for(tick=1;tick<=540;tick++){
            Time.update();
            float power=in.readFloat();
            float x=in.readFloat(),y=in.readFloat();
            u.set(x,y);u.vel.setZero();u.updateLastPosition();u.deltaX=u.deltaY=0;
            if(t.power!=null)t.power.status=power;
            if(item>=0){
                var it=Vars.content.item(item);
                while(t.acceptItem(t,it))t.handleItem(t,it);
            }
            refill(t,liquid);refill(t,fuel);
            if(b instanceof LaserTurret)refill(t,3);
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            t.heatReq=Math.max(b.heatRequirement,0);
            t.updateConsumption();
            t.updateTile();
            Groups.bullet.updatePhysics();Groups.bullet.update();Groups.bullet.collide();
            same("lock",in.readBoolean()?1:0,t.target==null?0:1);
            check("angle",t.rotation);
            check("length",t instanceof ContinuousTurretBuild c?c.lastLength:0);
            check("reload",t.reloadCounter);
            check("warmup",t.shootWarmup);check("eff",t.efficiency);check("potential",t.potentialEfficiency);
            check("aimX",t.targetPos.x);check("aimY",t.targetPos.y);
            check("health",u.health);check("shield",u.shield);
            check("liquid",t.liquids==null?0:t.liquids.currentAmount());
            same("shots",in.readInt(),t.totalShots);
            int count=in.readInt();
            same("bodies",count,Groups.bullet.size());
            for(int index=0;index<count;index++){
                int type=in.readShort();
                float px=in.readFloat(),py=in.readFloat(),age=in.readFloat(),vx=in.readFloat(),vy=in.readFloat();
                if(index>=Groups.bullet.size())continue;
                var q=Groups.bullet.index(index);
                same("type",type,q.type.id);
                same("x",px,q.x);same("y",py,q.y);same("age",age,q.time);
                same("vx",vx,q.vel.x);same("vy",vy,q.vel.y);
                bodies++;
            }
            if(in.readLong()!=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong())same("random",1,0);
            if(tick==1||tick%90==0){
                byte[] expected=in.readNBytes(in.readInt());
                var raw=new ByteArrayOutputStream();
                t.writeSync(arc.util.io.Writes.get(new DataOutputStream(raw)));
                int diff=Arrays.mismatch(expected,raw.toByteArray());
                if(diff!=-1) {
                    ++failed;
                    if(seen.add(ammo+"/bytes") && seen.size()<110)
                        System.err.println(block+"/"+ammo+" bytes at "+diff+" tick="+tick+" Rust="+HexFormat.of().formatHex(expected)+" JAR="+HexFormat.of().formatHex(raw.toByteArray()));
                }
            }
        }
        shots+=t.totalShots;
        if(u.health<100000)hits++;
        Groups.isClearing=true;Groups.bullet.clear();Groups.unit.clear();Groups.isClearing=false;
        tile.setAir();
        for(var cell:Vars.world.tiles){
            if(mindustry.entities.Fires.get(cell)!=null)mindustry.entities.Fires.remove(cell);
            if(mindustry.entities.Puddles.get(cell)!=null)mindustry.entities.Puddles.get(cell).remove();
        }
    }
    public static void main(String[] args) throws Exception{
        Version.init();CheckTerrain.init();
        String full = null;
        for (int side : new int[]{128,40}) {
            // A team owns its own quadtree. Discard the cached bounds
            // before moving the same target beyond the smaller world.
            Vars.state = new mindustry.core.GameState();
            Vars.state.rules.unitCap = 1000;
            Vars.world.resize(side, side).fill();
            var path=Path.of(args[0],"turret-hits-"+side+"-"+Version.buildString()+".bin");
            try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
                in=stream;
                for(int i=0;i<(side==128?64:3);i++){
                    run();
                    if (side==40 && block!=357) throw new AssertionError("missing Swarmer");
                }
                if(in.read()!=-1)throw new AssertionError("trailing hit data");
            }
            if(side==128)full="ticks="+(64*540)+" shots="+shots+" hits="+hits+" bodies="+bodies;
        }
        if(failed!=0)throw new AssertionError("turret hits differences "+failed);
        System.out.println("OK turret hits build="+Version.buildString()+" "+full+" smallTicks="+(3*540)+" totalShots="+shots+" totalBodies="+bodies);
    }
}
