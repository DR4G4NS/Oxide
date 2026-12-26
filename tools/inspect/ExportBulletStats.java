import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;

/** Kinematics and impact properties after content initialization. */
public final class ExportBulletStats {
    public static void main(String[] args) {
        arc.util.Log.logger = (level, text) -> {};
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\tspeed\tlifetime\tdamage\trange\tdrag\taccel\tinaccuracy\tangle_offset\trandom_angle_offset\tvelocity_scale_rand_min\tvelocity_scale_rand_max\tlife_scale_rand_min\tlife_scale_rand_max\trecoil\thoming_power\thoming_range\thoming_delay\tweave_scale\tweave_mag\trotate_speed\tfollow_aim_speed\tpierce_damage_factor\tmax_damage_fraction\tknockback\tbuilding_damage_multiplier\tshield_damage_multiplier\tarmor_multiplier\tblock_armor_multiplier\tsplash_damage\tsplash_damage_radius\tstatus_duration\theal_percent\theal_amount\tlifesteal\tlightning_damage\tlightning_cone\tlightning_angle\tcreate_chance\tkeep_velocity\tscale_keep_velocity\treflectable\tabsorbable\thittable\tpierce\tpierce_building\tpierce_armor\tremove_after_pierce\timpact\tsplash_damage_pierce\tscaled_splash_damage\tweave_random\tinstant_disappear\thit_under\tmake_fire\tsticky\tstatus_chance\tpierce_cap\tlightning\tlightning_length\tlightning_length_rand\tstatus\temp_radius\temp_unit_damage\temp_power_damage\temp_slowdown\temp_boost\temp_duration\tflak_range\tflak_delay\tflak_interval\texplode_delay\tfrag_bullet\tfrag_bullets\tfrag_on_hit\tfrag_on_despawn\tfrag_on_absorb\tfrag_offset_min\tfrag_offset_max\tfrag_velocity_min\tfrag_velocity_max\tfrag_life_min\tfrag_life_max\tfrag_random_spread\tfrag_spread\tfrag_angle\tpierce_frag_cap\tinterval_bullet\tinterval_bullets\tinterval_delay\tbullet_interval\tinterval_random_spread\tinterval_angle\tinterval_spread");
        for (var b : Vars.content.bullets()) {
            var emp=b instanceof mindustry.entities.bullet.EmpBulletType e ? e : null;
            var flak=b instanceof mindustry.entities.bullet.FlakBulletType f ? f : null;
            Object[] values = {
                b.id, b.speed, b.lifetime, b.damage, b.range, b.drag, b.accel, b.inaccuracy, b.angleOffset,
                b.randomAngleOffset, b.velocityScaleRandMin, b.velocityScaleRandMax, b.lifeScaleRandMin,
                b.lifeScaleRandMax, b.recoil, b.homingPower, b.homingRange, b.homingDelay, b.weaveScale,
                b.weaveMag, b.rotateSpeed, b.followAimSpeed, b.pierceDamageFactor, b.maxDamageFraction,
                b.knockback, b.buildingDamageMultiplier, b.shieldDamageMultiplier, b.armorMultiplier,
                b.blockArmorMultiplier, b.splashDamage, b.splashDamageRadius, b.statusDuration, b.healPercent,
                b.healAmount, b.lifesteal, b.lightningDamage, b.lightningCone, b.lightningAngle, b.createChance,
                b.keepVelocity, b.scaleKeepVelocity, b.reflectable, b.absorbable, b.hittable, b.pierce,
                b.pierceBuilding, b.pierceArmor, b.removeAfterPierce, b.impact, b.splashDamagePierce,
                b.scaledSplashDamage, b.weaveRandom, b.instantDisappear, b.hitUnder, b.makeFire, b.sticky,
                b.statusChance, b.pierceCap, b.lightning,
                b.lightningLength, b.lightningLengthRand, b.status == null ? -1 : b.status.id,
                emp == null ? 0f : emp.radius,
                emp == null || !emp.hitUnits ? 0f : emp.unitDamageScl,
                emp == null ? 0f : emp.powerDamageScl, emp == null ? 0f : emp.powerSclDecrease,
                emp == null ? 0f : emp.timeIncrease, emp == null ? 0f : emp.timeDuration,
                flak == null ? 0f : flak.explodeRange, flak == null ? 0f : flak.flakDelay,
                flak == null ? 0f : flak.flakInterval, flak == null ? 0f : flak.explodeDelay,
                b.fragBullet==null ? -1 : b.fragBullet.id, b.fragBullets, b.fragOnHit, b.fragOnDespawn,
                b.fragOnAbsorb,b.fragOffsetMin,b.fragOffsetMax,b.fragVelocityMin,b.fragVelocityMax,
                b.fragLifeMin,b.fragLifeMax,b.fragRandomSpread,b.fragSpread,b.fragAngle,b.pierceFragCap,
                b.intervalBullet==null ? -1 : b.intervalBullet.id,b.intervalBullets,b.intervalDelay,
                b.bulletInterval,b.intervalRandomSpread,b.intervalAngle,b.intervalSpread
            };
            var row = new java.util.StringJoiner("\t");
            for(Object v : values) row.add(String.valueOf(v));
            System.out.println(row);
        }
    }
}
