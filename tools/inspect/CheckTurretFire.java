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
import mindustry.world.blocks.defense.turrets.*;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;
import mindustry.world.blocks.defense.turrets.ContinuousTurret.ContinuousTurretBuild;
import mindustry.world.consumers.ConsumeLiquid;

/** Compare complete firing cycles. Ordinary projectiles are inspected at launch.
 * Sustained beams stay in the bullet group until the real emitter releases them. */
public final class CheckTurretFire {
    static int block,ammo,tick,failed,launches,rounds;
    static DataInputStream in;
    static final Set<String> seen=new LinkedHashSet<>();
    static void same(String key,float expected,float actual){
        if(Math.abs(expected-actual)<=0.0006f)return;
        ++failed;
        if(seen.add(block+"/"+key)&&seen.size()<110)
            System.err.println(block+"/"+ammo+" tick="+tick+" "+key+" Rust="+expected+" JAR="+actual);
    }
    static void check(String key,float actual) throws IOException{same(key,in.readFloat(),actual);}
    static void liquid(TurretBuild t,int id){
        if(id<0)return;
        var l=Vars.content.liquid(id);
        float amount=t.block.liquidCapacity-t.liquids.get(l);
        if(amount>0)t.liquids.add(l,amount);
    }
    static void inspect(TurretBuild t) throws Exception{
        check("rotation",t.rotation);
        check("beamLength",t instanceof ContinuousTurretBuild ct?ct.lastLength:0);
        check("reload",t.reloadCounter);
        check("warmup",t.shootWarmup);
        check("charge",t.charge);
        same("shoot",in.readBoolean()?1:0,t.isShooting?1:0);
        same("active",in.readBoolean()?1:0,t.wasShooting?1:0);
        same("total",in.readInt(),t.totalShots);
        same("pending",in.readInt(),t.queuedBullets);
        same("ammo",in.readShort(),t.totalAmmo);
        for(var l:Vars.content.liquids())check("liquid"+l.id,t.liquids==null?0:t.liquids.get(l));
        var bullets=new ArrayList<Bullet>();
        for(var b:Groups.bullet)bullets.add(b);
        int n=in.readUnsignedShort();
        same("bodies",n,bullets.size());
        for(int i=0;i<n;i++){
            if(i>=bullets.size()){in.skipNBytes(38);continue;}
            var b=bullets.get(i);
            same("type",in.readShort(),b.type.id);
            check("x",b.x);check("y",b.y);check("vx",b.vel.x);check("vy",b.vel.y);
            check("age",b.time);check("lifetime",b.lifetime);check("damage",b.damage);
            check("aimX",b.aimX);check("aimY",b.aimY);
        }
        var children=new ArrayList<Unit>();
        for(var u:Groups.unit)children.add(u);
        int count=in.readUnsignedByte();
        same("launched",count,children.size());
        launches+=children.size();
        for(int i=0;i<count;i++){
            if(i>=children.size()){in.skipNBytes(22);continue;}
            var u=children.get(i);
            same("missile",in.readShort(),u.type.id);
            check("mx",u.x);check("my",u.y);check("heading",u.rotation);
            check("speedX",u.vel.x);check("speedY",u.vel.y);
        }
    }
    static void clear(){
        Groups.isClearing=true;
        Groups.bullet.clear();
        Groups.unit.clear();
        Groups.isClearing=false;
    }
    static void run() throws Exception{
        block=in.readShort();
        int item=in.readShort(),liquid=in.readShort();
        ammo=in.readShort();
        var tile=Vars.world.tile(16,16);
        var b=(Turret)Vars.content.block(block);
        tile.setBlock(b,Team.sharded,0);
        var t=(TurretBuild)tile.build;
        t.placed();
        var fuel=b.findConsumer(c -> c instanceof ConsumeLiquid && c!=b.coolant) instanceof ConsumeLiquid c ? c : null;
        Time.clear();Time.time=240;Time.setInternalTime(240);
        Mathf.rand.setSeed(1111);
        for(tick=1;tick<=840;tick++){
            Time.update();
            t.targetPos.set(in.readFloat(),in.readFloat());
            t.logicShooting=in.readBoolean();
            t.logicControlTime=120;
            float power=in.readFloat();
            int coolant=in.readShort();
            if(t.power!=null)t.power.status=power;
            if(item>=0){
                var it=Vars.content.item(item);
                while(t.acceptItem(t,it))t.handleItem(t,it);
            }
            liquid(t,liquid);
            if(fuel!=null)liquid(t,fuel.liquid.id);
            liquid(t,coolant);
            t.heatReq=Math.max(b.heatRequirement,0);
            t.updateConsumption();
            t.updateTile();
            inspect(t);
            if(b instanceof ContinuousTurret || b instanceof LaserTurret)Groups.bullet.update();
            else clear();
            var r=new Rand(Mathf.rand.seed0,Mathf.rand.seed1);
            if(in.readLong()!=r.nextLong())same("random",1,0);
        }
        rounds+=t.totalShots;
        clear();
        tile.setAir();
    }
    public static void main(String[] args) throws Exception{
        Version.init();
        CheckTerrain.init();
        Vars.world.resize(64,64).fill();
        var path=Path.of(args[0],"firing-"+Version.buildString()+".bin");
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            in=stream;
            for(int i=0;i<67;i++)run();
            if(in.read()!=-1)throw new AssertionError("trailing rounds");
        }
        System.out.println("rounds="+rounds+" missiles="+launches+" mismatches="+failed);
        if(failed!=0)throw new AssertionError("turret fire differences "+failed);
        System.out.println("OK turret firing build="+Version.buildString()+" ticks="+(67*840));
        new CheckGunControl().run(args[0]);
    }
}
