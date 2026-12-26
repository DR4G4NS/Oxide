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
        Vars.content.init();
        System.out.println("# id entity_class health speed armor mounts build_speed mine_tier mine_speed item_capacity range accel drag rotate_speed omni_movement abilities mine_range build_range mine_walls mine_floor mine_hardness_scaling flowfield_path_type control_path_type can_drown drown_time_multiplier use_unit_cap logic_controllable player_controllable can_boost");
        for (UnitType type : Vars.content.units()) {
            System.out.printf(Locale.ROOT, "%d\t%d\t%s\t%s\t%s\t%d\t%s\t%d\t%s\t%d\t%s\t%s\t%s\t%s\t%b\t%d\t%s\t%s\t%b\t%b\t%b\t%d\t%d\t%b\t%s\t%b\t%b\t%b\t%b%n",
                type.id, type.constructor.get().classId(), type.health, type.speed, type.armor,
                type.weapons.size, type.buildSpeed, type.mineTier, type.mineSpeed, type.itemCapacity,
                type.range, type.accel, type.drag, type.rotateSpeed, type.omniMovement, type.abilities.size,
                type.mineRange, type.buildRange, type.mineWalls, type.mineFloor, type.mineHardnessScaling, type.flowfieldPathType,
                type.pathCostId, type.canDrown, type.drownTimeMultiplier, type.useUnitCap, type.logicControllable, type.playerControllable, type.canBoost);
        }
    }
}
