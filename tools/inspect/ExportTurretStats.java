import arc.Core;
import java.util.*;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.entities.Units.Sortf;
import mindustry.entities.UnitSorts;
import mindustry.entities.bullet.BulletType;
import mindustry.entities.pattern.*;
import mindustry.world.blocks.defense.turrets.*;
import mindustry.world.consumers.ConsumeLiquid;

/** Initialized firing parameters, allowed ammunition and complete barrel cycles. */
public final class ExportTurretStats {
    final List<String> turrets=new ArrayList<>(), rounds=new ArrayList<>(), ammo=new ArrayList<>();
    static void row(List<String> rows,Object... values){
        var text=new StringBuilder(Integer.toString(rows.size()));
        for(var v:values)text.append('\t').append(v);
        rows.add(text.toString());
    }
    static int priority(Sortf sort){
        if(sort==UnitSorts.closest)return 0;
        if(sort==UnitSorts.strongest)return 1;
        if(sort==UnitSorts.grouped)return 2;
        throw new IllegalArgumentException("Missing unit priority");
    }
    void ammo(Turret t,int item,int liquid,BulletType b){
        if(b.shootPattern!=null)throw new IllegalStateException("Per-ammo pattern "+b.id);
        row(ammo,t.id,item,liquid,b.id,b.ammoMultiplier,b.reloadMultiplier,b.rangeChange,
            b.minRangeChange,b.targetMissiles,b.targetBlocks,priority(b.unitSort),
            b.optimalLifeFract,t.shoot.shots,b.estimateDPS());
    }
    void record(Turret t){
        if(t instanceof ItemTurret it){
            for(var i:Vars.content.items())if(it.ammoTypes.containsKey(i))ammo(t,i.id,-1,it.ammoTypes.get(i));
        }else if(t instanceof ContinuousLiquidTurret cl){
            for(var l:Vars.content.liquids())if(cl.ammoTypes.containsKey(l))ammo(t,-1,l.id,cl.ammoTypes.get(l));
        }else if(t instanceof LiquidTurret lt){
            for(var l:Vars.content.liquids())if(lt.ammoTypes.containsKey(l))ammo(t,-1,l.id,lt.ammoTypes.get(l));
        }else if(t instanceof PowerTurret pt){
            ammo(t,-1,-1,pt.shootType);
        }else if(t instanceof ContinuousTurret ct){
            ammo(t,-1,-1,ct.shootType);
        }else throw new IllegalArgumentException(t.name);

        var pattern=t.shoot;
        var source=pattern instanceof ShootMulti m ? m.source : pattern;
        var summon=pattern instanceof ShootSummon s ? s : null;
        int count=source instanceof ShootBarrel b ? b.barrels.length/3 :
            source instanceof ShootAlternate a ? a.barrels : 1;
        var helix=pattern instanceof ShootMulti m && m.dest.length==1 && m.dest[0] instanceof ShootHelix h ? h : null;
        int[] barrel={0};
        int first=rounds.size(), cycles=0;
        do{
            int phase=cycles++;
            if(summon!=null){
                if(pattern.shots!=1)throw new IllegalStateException(t.name);
                row(rounds,t.id,phase,summon.x,summon.y,0f,pattern.firstShotDelay,0);
            }else{
                int[] index={0};
                pattern.shoot(barrel[0],(x,y,a,d,m)->{
                    if((m!=null)!=(helix!=null))throw new IllegalStateException(t.name);
                    int sign=m==null ? 0 : arc.math.Mathf.signs[index[0]++%2];
                    row(rounds,t.id,phase,x,y,a,d,sign);
                },()->barrel[0]++);
            }
            if(cycles>count)throw new IllegalStateException(t.name);
        }while(barrel[0]%count!=0);

        var ct=t instanceof ContinuousTurret c ? c : null;
        var lt=t instanceof LaserTurret l ? l : null;
        var fuel=t.findConsumer(c -> c instanceof ConsumeLiquid && c!=t.coolant) instanceof ConsumeLiquid c ? c : null;
        row(turrets,t.id,t.reload,t.rotateSpeed,t.range,t.trackingRange,t.minRange,
            t.maxAmmo,t.ammoPerShot,t.consumeAmmoOnce,t.targetAir,t.targetGround,t.targetBlocks,
            t.targetUnderBlocks,t.targetInterval,t.newTargetInterval,priority(t.unitSort),
            t.predictTarget,t.accurateDelay,t.moveWhileCharging,t.reloadWhileCharging,
            t.inaccuracy,t.velocityRnd,t.extraVelocity,t.lifeRnd,t.extraLife,t.scaleLifetimeOffset,
            t.shootCone,t.shootX,t.shootY,t.xRand,t.minWarmup,t.shootWarmupSpeed,t.linearWarmup,t.warmupMaintainTime,
            t.heatRequirement,t.maxHeatEfficiency,t.consPower==null?0f:t.consPower.usage,
            t.coolant==null?0f:t.coolant.amount,t.coolantMultiplier,
            fuel==null?-1:fuel.liquid.id,fuel==null?0f:fuel.amount,
            t instanceof ContinuousLiquidTurret l?l.liquidConsumed:0f,
            t instanceof LiquidTurret l && l.extinguish,
            lt==null?0f:lt.shootDuration,lt==null?1f:lt.firingMoveFract,
            ct!=null,ct==null||!Float.isFinite(ct.aimChangeSpeed)?-1f:ct.aimChangeSpeed,ct!=null&&ct.scaleDamageEfficiency,
            summon==null?0f:summon.radius,summon==null?0f:summon.spread,
            helix==null?0f:helix.scl,helix==null?0f:helix.mag,helix==null?0f:helix.offset,
            pattern.firstShotDelay,first,(rounds.size()-first)/cycles,cycles);
    }
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        var data=new ExportTurretStats();
        for(var b:Vars.content.blocks())if(b instanceof Turret t)data.record(t);
        String what=args.length==0 ? "turret" : args[0];
        switch(what){
            case "turret" -> output("block reload rotate_speed range tracking_range min_range max_ammo ammo_per_shot consume_once air ground blocks under_blocks target_interval switch_interval priority predict accurate_delay turn_charging reload_charging inaccuracy velocity_rand extra_velocity life_rand extra_life life_offset cone shoot_x shoot_y x_rand min_warmup warmup_speed linear_warmup warmup_hold heat max_heat power coolant coolant_multiplier fuel fuel_amount liquid_cost extinguish duration firing_speed continuous aim_speed scale_damage summon_radius summon_spread helix_scale helix_magnitude helix_offset charge start shots phases",data.turrets);
            case "ordnance" -> output("block item liquid bullet multiplier reload_multiplier range_change min_range_change missiles blocks priority optimal_life pattern_shots dps_estimate",data.ammo);
            case "barrel" -> output("block phase x y angle delay helix",data.rounds);
            default -> throw new IllegalArgumentException(what);
        }
    }
    static void output(String keys,List<String> rows){
        System.out.println("# id\t"+keys.replace(' ','\t'));
        rows.forEach(System.out::println);
    }
}
