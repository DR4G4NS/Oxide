import arc.Core;
import java.util.Locale;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.game.Team;
import mindustry.logic.Ranged;
import mindustry.world.meta.BlockFlag;
import mindustry.world.blocks.defense.Wall;
import mindustry.world.blocks.defense.ShieldWall;
import mindustry.world.blocks.production.GenericCrafter;
import mindustry.world.blocks.production.Pump;
import mindustry.world.blocks.storage.CoreBlock;
import mindustry.world.blocks.storage.StorageBlock;
import mindustry.world.blocks.production.SolidPump;

/** Initialized storage, consumption and sensing values, prior to feeding the building. */
public final class ExportBlockStats {
    public static void main(String[] args) {
        arc.util.Log.logger = (level, text) -> {};
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new mindustry.core.GameState();
        Vars.content.init();
        Vars.world = new mindustry.core.World();
        Vars.world.resize(32,32).fill();
        Vars.player = mindustry.gen.Player.create();
        var bytes = new java.io.ByteArrayOutputStream();
        var tailWriter = arc.util.io.Writes.get(new java.io.DataOutputStream(bytes));
        System.out.println("# id\tflags\titems\tliquids\talways_allow_deposit\titem_capacity\tliquid_capacity\tpower_capacity\trange\tliquid_filter\titem_filter\thas_building\thas_items\thas_liquids\toutput_liquid\tpump_liquid\tfloor_speed\tfloor_drag\tdrown_time\tshallow\tis_liquid\tfloor_damage\tfloor_status\tfloor_status_duration\tliquid_drop\tliquid_multiplier\tsize\tinsulated\tbase_explosiveness\texplosiveness_scale\tflammability_scale\texplosion_item_cap\tbuffered_power\ttargetable\ttarget_priority\tdeflect_chance\tlightning_chance\tlightning_damage\tlightning_length\tshield_health\tbreak_cooldown\tregen_speed\tabsorb_lasers\tcan_overdrive\thas_power\tpower_usage\trevision\tunloadable\tis_duct\tno_update_disabled\tliquid_pressure\tinstant_transfer\toutput_items\tempty_tail\tseparate_item_capacity\tinstant_deconstruct\tlogic_config\tfuel_duration\tpower_production\tcraft_time\twarmup_speed\theat_output\theat_rate\tsuppressable\tunit_move_breakable\trebuildable\tconveyor_or_conduit\tcrush_fragile\tcrush_damage_multiplier\tbase_score\tcategory\tdrill\tresource_anchor\tsandbox_only\tpayload_path\tsolidifies\tplaceable_floor\tfloating\tplaceable_liquid\trequires_water\tenv_enabled\tenv_required\tenv_disabled\tattack_range\tauto_reset_enabled\tupdate\tcreates_block_unit\tcore_merge\tincinerate_non_buildable\tunbuffered_consumer\tpower_consumer_only");
        for (var block : Vars.content.blocks()) {
            int flags = 0, liquids = 0, items = 0;
            for (var flag : BlockFlag.all) if (block.flags.contains(flag)) flags |= 1 << flag.ordinal();
            for (var liquid : Vars.content.liquids()) if (liquid.id < block.liquidFilter.length && block.consumesLiquid(liquid)) liquids |= 1 << liquid.id;
            for (var item : Vars.content.items()) if (item.id < block.itemFilter.length && block.consumesItem(item)) items |= 1 << item.id;
            var random=arc.math.Mathf.rand;
            var expected=new arc.math.Rand(random.seed0,random.seed1);
            var build = block.hasBuilding() ? block.newBuilding().create(block, Team.sharded) : null;
            boolean createsBlockUnit =
                build instanceof mindustry.world.blocks.defense.turrets.Turret.TurretBuild ||
                build instanceof mindustry.world.blocks.defense.BuildTurret.BuildTurretBuild;
            if(createsBlockUnit){
                for(int i=0;i<3;i++)expected.nextFloat();
                if(random.seed0!=expected.seed0 || random.seed1!=expected.seed1){
                    throw new AssertionError("block unit timers "+block);
                }
            }
            bytes.reset();
            if (build != null) {
                build.tile = Vars.world.tile(16,16);
                build.set(128,128);
                build.write(tailWriter);
            }
            int control = 0;
            if(block.logicConfigurable){
                Class<?>[] kinds={mindustry.type.Item.class,mindustry.world.Block.class,mindustry.type.Liquid.class,
                                  mindustry.type.UnitType.class,void.class};
                for(int i=0;i<kinds.length;i++)if(block.configurations.containsKey(kinds[i]))control|=1<<i;
            }
            float range = build instanceof Ranged r ? r.range() : 0f;
            int output = block instanceof GenericCrafter c && c.outputLiquid != null ? c.outputLiquid.liquid.id : -1;
            var floor = block instanceof mindustry.world.blocks.environment.Floor f ? f : null;
            int pump = block instanceof SolidPump s ? s.result.id : block instanceof Pump ? -2 : -1;
            Wall wall = block instanceof Wall w ? w : null;
            ShieldWall shield = block instanceof ShieldWall s ? s : null;
            System.out.printf(Locale.ROOT, "%d\t%d\t%d\t%s\t%b\t%d\t%s\t%s\t%s\t%d\t%d\t%b\t%b\t%b\t%d\t%d\t%s\t%s\t%s\t%b\t%b\t%s\t%d\t%s\t%d\t%s\t%d\t%b\t%s\t%s\t%s\t%d\t%b\t%b\t%s\t%s\t%s\t%s\t%d\t%s\t%s\t%s\t%b\t%b\t%b\t%s\t%d\t%b\t%b\t%b\t%s\t%b\t%b\t%d\t%b\t%b\t%d\t%s\t%s\t%s\t%s\t%s\t%s\t%b\t%b\t%b\t%b\t%b\t%s\t%s\t%d\t%b\t%b\t%b\t%b\t%b\t%b\t%b\t%b\t%b\t%d\t%d\t%d\t%s\t%b\t%b\t%b\t%b\t%b\t%b\t%b%n", block.id, flags,
                block.hasItems ? block.itemCapacity : 0,
                block.hasLiquids ? block.liquidCapacity : 0f, block.alwaysAllowDeposit,
                block.itemCapacity, block.liquidCapacity, block.consPower == null ? 0f : block.consPower.capacity,
                range, liquids, items, block.hasBuilding(), block.hasItems, block.hasLiquids, output, pump,
                floor == null ? 1f : floor.speedMultiplier,
                floor == null ? 1f : floor.dragMultiplier,
                floor == null ? 0f : floor.drownTime,
                floor != null && floor.shallow,
                floor != null && floor.isLiquid,
                floor == null ? 0f : floor.damageTaken,
                floor == null || floor.status == null || floor.status.id == 0 ? -1 : floor.status.id,
                floor == null || floor.status == null || floor.status.id == 0 ? 0f : floor.statusDuration,
                floor == null || floor.liquidDrop == null ? -1 : floor.liquidDrop.id,
                floor == null ? 1f : floor.liquidMultiplier,
                block.size,
                block.insulated,
                block.baseExplosiveness,
                block.explosivenessScale,
                block.flammabilityScale,
                build == null ? 0 : build.explosionItemCap(),
                block.consPower != null && block.consPower.buffered,
                block.targetable, block.priority,
                wall == null ? -1f : wall.chanceDeflect,
                wall == null ? -1f : wall.lightningChance,
                wall == null ? 0f : wall.lightningDamage,
                wall == null ? 0 : wall.lightningLength,
                shield == null ? 0f : shield.shieldHealth,
                shield == null ? 0f : shield.breakCooldown,
                shield == null ? 0f : shield.regenSpeed,
                block.absorbLasers, block.canOverdrive, block.hasPower,
                block.consPower == null ? 0f : block.consPower.usage,
                build == null ? 0 : build.version(),
                block.unloadable, block.isDuct, block.noUpdateDisabled, block.liquidPressure,
                block.instantTransfer, block.outputsItems(), bytes.size(), block.separateItemCapacity, block.instantDeconstruct, control,
                block instanceof mindustry.world.blocks.power.ConsumeGenerator gen ? gen.itemDuration : 0f,
                block instanceof mindustry.world.blocks.power.PowerGenerator source ? source.powerProduction : 0f,
                block instanceof GenericCrafter c ? c.craftTime : 0f,
                block instanceof GenericCrafter c ? c.warmupSpeed : 0f,
                block instanceof mindustry.world.blocks.heat.HeatProducer h ? h.heatOutput : 0f,
                block instanceof mindustry.world.blocks.heat.HeatProducer h ? h.warmupRate : 0f,block.suppressable,block.unitMoveBreakable,
                block.rebuildable,
                block instanceof mindustry.world.blocks.distribution.Conveyor ||
                block instanceof mindustry.world.blocks.liquid.Conduit,
                block.crushFragile, block.crushDamageMultiplier,
                block.buildTime > 0f && block.buildCostMultiplier > 0f ?
                    arc.math.Mathf.pow(block.buildTime / block.buildCostMultiplier, 1.4f) : 0f,
                block.category.ordinal(), block instanceof mindustry.world.blocks.production.Drill,
                block instanceof Pump || block instanceof mindustry.world.blocks.production.Drill,
                block.buildVisibility == mindustry.world.meta.BuildVisibility.sandboxOnly,
                block instanceof mindustry.world.blocks.payloads.PayloadConveyor ||
                block instanceof mindustry.world.blocks.payloads.PayloadBlock,
                block.solidifes, floor != null && floor.placeableOn, block.floating,
                block.placeableLiquid, block.requiresWater,
                block.envEnabled,block.envRequired,block.envDisabled,block.attacks ? range : 0f,block.autoResetEnabled, block.update,
                createsBlockUnit, block instanceof StorageBlock s && !(block instanceof CoreBlock) && s.coreMerge,
                block instanceof CoreBlock core && core.incinerateNonBuildable,
                block.consPower != null && !block.consPower.buffered,
                block.hasPower && block.consumesPower && !block.outputsPower && !block.conductivePower);
        }
    }
}
