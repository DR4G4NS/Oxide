import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.type.CellLiquid;

/** Properties of liquid modules, puddles, fuel and accepted coolants. */
public final class ExportLiquidStats {
    public static void main(String[] args) {
        arc.util.Log.logger = (level, text) -> {};
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\texplosiveness\tflammability\ttemperature\theat_capacity\tviscosity\tgas\tcoolant\tblock_reactive\tmove_through_blocks\tincinerable\tboil_point\tcap_puddles\teffect\tcan_stay_on\tspread_target\tmax_spread\tspread_conversion\tspread_damage\tremove_scaling");
        for (var liquid : Vars.content.liquids()) {
            CellLiquid cell = liquid instanceof CellLiquid c ? c : null;
            int canStayOn = 0;
            for(var base : Vars.content.liquids()) if(liquid.canStayOn.contains(base)) canStayOn |= 1 << base.id;
            System.out.printf(java.util.Locale.ROOT, "%d\t%s\t%s\t%s\t%s\t%s\t%b\t%b\t%b\t%b\t%b\t%s\t%b\t%d\t%d\t%d\t%s\t%s\t%s\t%s%n",
                liquid.id, liquid.explosiveness, liquid.flammability, liquid.temperature,
                liquid.heatCapacity, liquid.viscosity, liquid.gas, liquid.coolant,
                liquid.blockReactive, liquid.moveThroughBlocks, liquid.incinerable,
                liquid.boilPoint, liquid.capPuddles, liquid.effect == null ? -1 : liquid.effect.id, canStayOn,
                cell == null || cell.spreadTarget == null ? -1 : cell.spreadTarget.id,
                cell == null ? 0f : cell.maxSpread, cell == null ? 0f : cell.spreadConversion,
                cell == null ? 0f : cell.spreadDamage, cell == null ? 0f : cell.removeScaling);
        }
    }
}
