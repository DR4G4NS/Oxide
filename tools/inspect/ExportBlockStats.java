import arc.Core;
import java.util.Locale;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.game.Team;
import mindustry.logic.Ranged;
import mindustry.world.meta.BlockFlag;
import mindustry.world.blocks.production.GenericCrafter;
import mindustry.world.blocks.production.Pump;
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
        System.out.println("# id\tflags\titems\tliquids\talways_allow_deposit\titem_capacity\tliquid_capacity\tpower_capacity\trange\tliquid_filter\titem_filter\thas_building\thas_items\thas_liquids\toutput_liquid\tpump_liquid\tfloor_speed\tfloor_drag\tdrown_time\tshallow\tis_liquid\tfloor_damage\tfloor_status\tfloor_status_duration\tliquid_drop\tliquid_multiplier\tsize\tinsulated\tbase_explosiveness\texplosiveness_scale\tflammability_scale\texplosion_item_cap\tbuffered_power");
        for (var block : Vars.content.blocks()) {
            int flags = 0, liquids = 0, items = 0;
            for (var flag : BlockFlag.all) if (block.flags.contains(flag)) flags |= 1 << flag.ordinal();
            for (var liquid : Vars.content.liquids()) if (liquid.id < block.liquidFilter.length && block.consumesLiquid(liquid)) liquids |= 1 << liquid.id;
            for (var item : Vars.content.items()) if (item.id < block.itemFilter.length && block.consumesItem(item)) items |= 1 << item.id;
            var build = block.hasBuilding() ? block.newBuilding().create(block, Team.sharded) : null;
            float range = build instanceof Ranged r ? r.range() : 0f;
            int output = block instanceof GenericCrafter c && c.outputLiquid != null ? c.outputLiquid.liquid.id : -1;
            var floor = block instanceof mindustry.world.blocks.environment.Floor f ? f : null;
            int pump = block instanceof SolidPump s ? s.result.id : block instanceof Pump ? -2 : -1;
            System.out.printf(Locale.ROOT, "%d\t%d\t%d\t%s\t%b\t%d\t%s\t%s\t%s\t%d\t%d\t%b\t%b\t%b\t%d\t%d\t%s\t%s\t%s\t%b\t%b\t%s\t%d\t%s\t%d\t%s\t%d\t%b\t%s\t%s\t%s\t%d\t%b%n", block.id, flags,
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
                block.consPower != null && block.consPower.buffered);
        }
    }
}
