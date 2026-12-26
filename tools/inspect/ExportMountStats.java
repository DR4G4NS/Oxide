import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.entities.pattern.*;
import mindustry.type.weapons.*;

/** Mounts in the initialized unit order, including flipped copies. */
public final class ExportMountStats {
    public static void main(String[] args) {
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\tunit\tindex\tbullet\tother_side\tmirror\tflip_sprite\talternate\trotate\tcontinuous\talways_continuous\tcontrollable\tai_controllable\talways_shooting\tauto_target\tpredict_target\tuse_attack_range\tlinear_warmup\tignore_rotation\tno_attack\tshoot_on_death\tx\ty\tshoot_x\tshoot_y\tx_rand\ty_rand\treload\tinaccuracy\tvelocity_rnd\textra_velocity\tlife_rnd\textra_life\tbase_rotation\trotation_limit\trotate_speed\tshoot_cone\tmin_warmup\tshoot_warmup_speed\tmin_shoot_velocity\tmax_shoot_velocity\ttarget_interval\ttarget_switch_interval\tshoot_status_duration\trange\tshoot_status\tkills_owner\trepair_beam\tpoint_defense\tshots\tdelay\tshot_delay\tspread\tbarrels\tbarrel_offset\tbarrel_spacing\thelix_scale\thelix_magnitude\thelix_offset\ttarget_buildings\ttarget_units\trepair_speed\tfraction_repair_speed\trecent_damage_multiplier");
        int id=0;
        for(var u:Vars.content.units()){
            for(int index=0;index<u.weapons.size;index++){
                var w=u.weapons.get(index);
                var a=w.shoot instanceof ShootAlternate t ? t : null;
                var h=w.shoot instanceof ShootHelix t ? t : null;
                if(w.shoot.getClass()!=ShootPattern.class && w.shoot.getClass().getSuperclass()!=ShootPattern.class && h==null && a==null && !(w.shoot instanceof ShootSpread))
                    throw new AssertionError("Unhandled pattern "+w.shoot.getClass());
                var heal=w instanceof RepairBeamWeapon t ? t : null;
                Object[] values={
                    id++,
                    u.id,
                    index,
                    w.bullet.id,
                    w.otherSide,
                    w.mirror,
                    w.flipSprite,
                    w.alternate,
                    w.rotate,
                    w.continuous,
                    w.alwaysContinuous,
                    w.controllable,
                    w.aiControllable,
                    w.alwaysShooting,
                    w.autoTarget,
                    w.predictTarget,
                    w.useAttackRange,
                    w.linearWarmup,
                    w.ignoreRotation,
                    w.noAttack,
                    w.shootOnDeath,
                    w.x,
                    w.y,
                    w.shootX,
                    w.shootY,
                    w.xRand,
                    w.yRand,
                    w.reload,
                    w.inaccuracy,
                    w.velocityRnd,
                    w.extraVelocity,
                    w.lifeRnd,
                    w.extraLife,
                    w.baseRotation,
                    w.rotationLimit,
                    w.rotateSpeed,
                    w.shootCone,
                    w.minWarmup,
                    w.shootWarmupSpeed,
                    w.minShootVelocity,
                    w.maxShootVelocity,
                    w.targetInterval,
                    w.targetSwitchInterval,
                    w.shootStatusDuration,
                    w.range(),
                    w.shootStatus == null ? -1 : w.shootStatus.id,
                    w.bullet.killShooter,
                    w instanceof RepairBeamWeapon,
                    w instanceof PointDefenseWeapon,
                    w.shoot.shots,
                    w.shoot.firstShotDelay,
                    w.shoot.shotDelay,
                    w.shoot instanceof ShootSpread f ? f.spread : 0f,
                    a == null ? 1 : a.barrels,
                    a == null ? 0 : a.barrelOffset,
                    a == null ? 0f : a.mirror ? -a.spread : a.spread,
                    h == null ? 0f : h.scl,
                    h == null ? 0f : h.mag,
                    h == null ? 0f : h.offset,
                    heal != null && heal.targetBuildings,
                    heal != null && heal.targetUnits,
                    heal == null ? 0f : heal.repairSpeed,
                    heal == null ? 0f : heal.fractionRepairSpeed,
                    heal == null ? 1f : heal.recentDamageMultiplier
                };
                var row=new java.util.StringJoiner("\t");
                for(Object v:values) row.add(String.valueOf(v));
                System.out.println(row);
            }
        }
    }
}
