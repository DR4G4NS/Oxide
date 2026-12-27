import arc.Core;
import java.util.Locale;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.type.UnitType;

/** Registry values after UnitType.init, including any mirrored weapon mounts. */
public final class ExportUnitStats {
    public static void main(String[] args) {
        arc.util.Log.logger = (level, text) -> {};
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new mindustry.core.GameState();
        Vars.content.init();
        System.out.println("# id entity_class health speed armor mounts build_speed mine_tier mine_speed item_capacity range accel drag rotate_speed omni_movement abilities mine_range build_range mine_walls mine_floor mine_hardness_scaling flowfield_path_type control_path_type can_drown drown_time_multiplier use_unit_cap logic_controllable player_controllable can_boost internal is_enemy ground_solidity allowed_in_payloads payload_capacity default_command commands stances env_enabled env_disabled env_required command_ai mine_items boost_when_mining max_range type_payload_capacity boost_multiplier rise_speed descent_speed wobble floor_multiplier hovering mech tank crawl water_move leg_count leg_length leg_base_offset leg_straightness base_leg_straightness leg_straight_length lock_leg_base crawl_slowdown crawl_slowdown_frac rotate_move_first strafe_penalty leg_groups leg_forward_scale leg_move_space leg_pair_offset leg_length_scale leg_min_length leg_max_length leg_continuous immunities create_wreck crash_damage_multiplier fall_speed wreck_health_multiplier hittable killable vulnerable_with_payloads\ttargetable\tknockback_multiplier\ttarget_air\ttarget_ground\tface_target\tauto_drop_bombs\tsingle_target\ttarget_under_blocks\tcircle_target\taim_dst\tauto_find_target\tcircle_target_radius\tinitial_shield\tinitial_ability\tbase_rotate_speed\tleg_splash_damage\tleg_splash_range\tboost_when_building\trotate_to_building\tcan_attack\twave_ai\ttarget_flags\tbounded\tcrush_damage\tcrush_fragile\tdeath_spawn\tdeath_count\tdeath_extra\tdeath_spread\tdeath_facing\tdeath_liquid\tdeath_amount\tdeath_rad_scale\tdeath_amount_scale\tdeath_noise_mag\tdeath_noise_scl\twalk_sound\tdps_estimate");
        Vars.state.rules.waves = true;
        for (UnitType type : Vars.content.units()) {
            var ai=type.create(mindustry.game.Team.crux).controller().getClass().getSimpleName();
            if (type.targetFlags.length>4) throw new AssertionError(type);
            long targets=0;
            for(int i=0;i<type.targetFlags.length;i++){
                var flag=type.targetFlags[i];
                targets |= (flag==null ? 255L : 1L+flag.ordinal()) << (i*8);
            }
            mindustry.entities.abilities.SpawnDeathAbility death=null;
            mindustry.entities.abilities.LiquidExplodeAbility spill=null;
            for(var ability:type.abilities){
                if(ability instanceof mindustry.entities.abilities.LiquidExplodeAbility liquid){
                    if(spill!=null || death!=null)throw new AssertionError("unexpected death ability order "+type);
                    spill=liquid;
                }
                if(ability instanceof mindustry.entities.abilities.SpawnDeathAbility child){
                    if(death!=null)throw new AssertionError("multiple death spawns "+type);
                    death=child;
                }
            }
            var created=type.create(mindustry.game.Team.sharded);
            for(int i=1;i<created.abilities.length;i++){
                if(created.abilities[i].data!=0)throw new AssertionError("additional initial ability "+type+"["+i+"]");
            }
            var probe = type.constructor.get();
            probe.type = type;
            probe.elevation = 0;
            probe.team = mindustry.game.Team.sharded;
            int immunities = 0;
            for (var effect : type.immunities) {
                if (effect.id < 0 || effect.id >= 31) throw new AssertionError(effect.name);
                immunities |= 1 << effect.id;
            }
            int commands = 0, stances = 0, mineItems = 0;
            for (var item : type.mineItems) mineItems |= 1 << item.id;
            for (var command : type.commands) commands |= 1 << command.id;
            for (var stance : type.stances) stances |= 1 << stance.id;
            System.out.printf(Locale.ROOT, "%d\t%d\t%s\t%s\t%s\t%d\t%s\t%d\t%s\t%d\t%s\t%s\t%s\t%s\t%b\t%d\t%s\t%s\t%b\t%b\t%b\t%d\t%d\t%b\t%s\t%b\t%b\t%b\t%b\t%b\t%b\t%b\t%b\t%s\t%d\t%d\t%d\t%d\t%d\t%d\t%b\t%d\t%b\t%s\t%s\t%s\t%s\t%s\t%b\t%s\t%b\t%b\t%b\t%b\t%b\t%d\t%s\t%s\t%s\t%s\t%s\t%b\t%s\t%s\t%b\t%s\t%d\t%s\t%s\t%s\t%s\t%s\t%s\t%b\t%d\t%b\t%s\t%s\t%s\t%b\t%b\t%b\t%b\t%s\t%b\t%b\t%b\t%b\t%b\t%b\t%b\t%s\t%b\t%s\t%s\t%s\t%s\t%s\t%s\t%b\t%b\t%b\t%s\t%d\t%b\t%s\t%b\t%d\t%d\t%d\t%s\t%b\t%d\t%s\t%s\t%s\t%s\t%s\t%b\t%s%n",
                type.id, type.constructor.get().classId(), type.health, type.speed, type.armor,
                type.weapons.size, type.buildSpeed, type.mineTier, type.mineSpeed, type.itemCapacity,
                type.range, type.accel, type.drag, type.rotateSpeed, type.omniMovement, type.abilities.size,
                type.mineRange, type.buildRange, type.mineWalls, type.mineFloor, type.mineHardnessScaling, type.flowfieldPathType,
                type.pathCostId, type.canDrown, type.drownTimeMultiplier, type.useUnitCap, type.logicControllable, type.playerControllable, type.canBoost,
                type.internal,
                type.isEnemy,
                probe.solidity() != null,
                type.allowedInPayloads,
                probe instanceof mindustry.gen.Payloadc ? type.payloadCapacity : 0f,
                type.defaultCommand == null ? 0 : type.defaultCommand.id,
                commands,
                stances,
                type.envEnabled,
                type.envDisabled,
                type.envRequired,
                type.createController(probe) instanceof mindustry.ai.types.CommandAI,
                mineItems, type.boostWhenMining, type.maxRange, type.payloadCapacity,
                type.boostMultiplier, type.riseSpeed, type.descentSpeed, type.wobble, type.floorMultiplier,
                type.hovering,
                probe instanceof mindustry.gen.Mechc,
                probe instanceof mindustry.gen.Tankc,
                probe instanceof mindustry.gen.Crawlc,
                probe instanceof mindustry.gen.WaterMovec || probe instanceof mindustry.gen.WaterCrawlc,
                probe instanceof mindustry.gen.Legsc ? type.legCount : 0,
                type.legLength,
                type.legBaseOffset,
                type.legStraightness,
                type.baseLegStraightness,
                type.legStraightLength,
                type.lockLegBase,
                type.crawlSlowdown,
                type.crawlSlowdownFrac,
                type.rotateMoveFirst,
                type.strafePenalty,
                type.legGroupSize,
                type.legForwardScl,
                type.legMoveSpace,
                type.legPairOffset,
                type.legLengthScl,
                type.legMinLength,
                type.legMaxLength,
                type.legContinuousMove,
                immunities,
                type.createWreck,
                type.crashDamageMultiplier,
                type.fallSpeed,
                type.wreckHealthMultiplier,
                type.hittable,
                type.killable,
                type.vulnerableWithPayloads,
                type.targetable, type.knockbackMultiplier,
                type.targetAir, type.targetGround, type.faceTarget, type.autoDropBombs, type.singleTarget, type.targetUnderBlocks, type.circleTarget, type.aimDst, type.autoFindTarget, type.circleTargetRadius,
                created.shield, created.abilities.length==0?0f:created.abilities[0].data,type.baseRotateSpeed,type.legSplashDamage,type.legSplashRange,
                type.boostWhenBuilding, type.rotateToBuilding, type.canAttack, ai, targets, type.bounded, type.crushDamage, type.crushFragile,
                death==null ? -1 : death.unit.id, death==null ? 0 : death.amount, death==null ? 0 : death.randAmount,
                death==null ? 0f : death.spread, death!=null && death.faceOutwards,
                spill==null ? -1 : spill.liquid.id, spill==null ? 0f : spill.amount,
                spill==null ? 0f : spill.radScale, spill==null ? 0f : spill.radAmountScale,
                spill==null ? 0f : spill.noiseMag, spill==null ? 0f : spill.noiseScl,
                type.emitWalkEffect && type.emitWalkSound, type.dpsEstimate);
        }
    }
}
