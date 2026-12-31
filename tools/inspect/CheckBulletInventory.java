import arc.Core;
import arc.Settings;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.ContentLoader;
import mindustry.entities.bullet.*;
import mindustry.type.weapons.*;
import mindustry.world.blocks.defense.turrets.*;
import mindustry.world.blocks.distribution.MassDriver;

/** Discover consumers and applicable mechanics from initialized content.
 * Only a reviewed inventory entry can claim an implementation. With no
 * arguments this prints the applicability matrix, using '?' for each path. */
public final class CheckBulletInventory {
    static final Map<BulletType,Set<String>> users=new IdentityHashMap<>();
    static final Set<BulletType> point=new HashSet<>(), repair=new HashSet<>(),
        build=new HashSet<>(), arcs=new HashSet<>();

    static void use(BulletType type,String name){
        if(type!=null)users.computeIfAbsent(type,k->new TreeSet<>()).add(name);
    }
    static boolean lightning(BulletType b){
        return b.lightning>0 || b instanceof LightningBulletType ||
            (b instanceof LaserBulletType laser && laser.lightningSpacing>0);
    }
    static void collect(){
        use(Bullets.fireball,"fireball");
        for(var unit:Vars.content.units())for(var w:unit.weapons){
            if(w instanceof PointDefenseWeapon)point.add(w.bullet);
            if(w instanceof RepairBeamWeapon)repair.add(w.bullet);
            if(w instanceof BuildWeapon)build.add(w.bullet);
            use(w.bullet,unit.name+(w.shootOnDeath?".terminal":w instanceof BuildWeapon?".build":""));
        }
        for(var block:Vars.content.blocks()){
            if(block instanceof ItemTurret t)
                for(var a:t.ammoTypes)use(a.value,t.name+"."+a.key.name);
            if(block instanceof LiquidTurret t)
                for(var a:t.ammoTypes)use(a.value,t.name+"."+a.key.name);
            if(block instanceof ContinuousLiquidTurret t){
                for(var a:t.ammoTypes)use(a.value,t.name+"."+a.key.name);
            }else if(block instanceof ContinuousTurret t)use(t.shootType,t.name);
            if(block instanceof PowerTurret t)use(t.shootType,t.name);
            if(block instanceof MassDriver driver)use(driver.bullet,block.name);
        }
        for(var b:Vars.content.bullets()){
            use(b.fragBullet,"fragment."+b.id);
            use(b.intervalBullet,"interval."+b.id);
            for(var child:b.spawnBullets)use(child,"spawn."+b.id);
            if(lightning(b)){
                use(b.lightningType,"arc."+b.id);
                arcs.add(b.lightningType);
            }
        }
        use(Bullets.damageLightning,"lightning");
        use(Bullets.damageLightningGround,"lightning-ground");
        use(Bullets.damageLightningAir,"lightning-air");
        arcs.addAll(List.of(Bullets.damageLightning,Bullets.damageLightningGround,Bullets.damageLightningAir));
    }

    static boolean[] applicable(BulletType b){
        boolean proxy=repair.contains(b)||point.contains(b)||build.contains(b);
        boolean ray=b instanceof ContinuousBulletType || b instanceof LaserBulletType ||
            b instanceof SapBulletType || b instanceof RailBulletType ||
            b instanceof ShrapnelBulletType || b instanceof PointLaserBulletType;
        boolean direct=arcs.contains(b)||(!proxy && b.spawnUnit==null && !(b instanceof LightningBulletType)
            && (ray || b.collides && b.damage>0));
        return new boolean[]{
            direct,
            b.splashDamageRadius>0 || b instanceof MassDriverBolt,
            b.pierce || b.pierceBuilding,
            b.status!=null && b.status!=StatusEffects.none,
            b.fragBullet!=null || b.intervalBullet!=null || !b.spawnBullets.isEmpty(),
            b instanceof ContinuousBulletType || b instanceof PointLaserBulletType,
            lightning(b) || arcs.contains(b),
            repair.contains(b) || b.heals() || b.lifesteal>0 || b instanceof SapBulletType,
            point.contains(b),
            b.spawnUnit!=null || b.despawnUnit!=null,
            b.sticky
        };
    }

    public static void main(String[] args)throws Exception{
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new Settings();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        collect();
        var rows=new TreeMap<Integer,String[]>();
        if(args.length>0){
            for(String line:Files.readAllLines(Path.of(args[0]))){
                if(line.isBlank()||line.startsWith("#"))continue;
                var f=line.split("\t",-1);
                if(f.length!=13 || rows.put(Integer.parseInt(f[0]),f)!=null)
                    throw new AssertionError("malformed or duplicate inventory row "+line);
            }
        }
        int count=0,paths=0;
        for(var b:Vars.content.bullets()){
            if(b==Bullets.placeholder || b==Bullets.spaceLiquid)continue;
            if(!users.containsKey(b))throw new AssertionError("unidentified consumer of "+b.id);
            var names=String.join(",",users.get(b));
            var mask=applicable(b);
            ++count;
            if(args.length==0){
                System.out.print(b.id+"\t"+names);
                for(boolean needed:mask)System.out.print(needed?"\t?":"\t—");
                System.out.println();
                continue;
            }
            var f=rows.remove((int)b.id);
            if(f==null || !f[1].equals(names))throw new AssertionError("expected "+b.id+" "+names);
            for(int i=0;i<mask.length;i++){
                String cell=f[i+2];
                boolean covered=cell.equals("IMPLEMENTED")||cell.equals("DEVIATION");
                if(mask[i]?!covered:!cell.equals("—"))
                    throw new AssertionError("bullet "+b.id+" column "+(i+2)+" value "+cell);
                if(covered)paths++;
            }
        }
        if(!rows.isEmpty())throw new AssertionError("extra bullet IDs "+rows.keySet());
        if(args.length>0)System.out.println("OK bullet inventory ids="+count+" paths="+paths);
    }
}
