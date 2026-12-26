import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;

/** Properties of liquid modules, puddles, fuel and accepted coolants. */
public final class ExportLiquidStats {
    public static void main(String[] args) {
        arc.util.Log.logger = (level, text) -> {};
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\texplosiveness\tflammability\ttemperature\theat_capacity\tviscosity\tgas\tcoolant\tblock_reactive\tmove_through_blocks\tincinerable\tboil_point\tcap_puddles\teffect");
        for (var liquid : Vars.content.liquids()) {
            System.out.printf(java.util.Locale.ROOT, "%d\t%s\t%s\t%s\t%s\t%s\t%b\t%b\t%b\t%b\t%b\t%s\t%b\t%d%n",
                liquid.id, liquid.explosiveness, liquid.flammability, liquid.temperature,
                liquid.heatCapacity, liquid.viscosity, liquid.gas, liquid.coolant,
                liquid.blockReactive, liquid.moveThroughBlocks, liquid.incinerable,
                liquid.boilPoint, liquid.capPuddles, liquid.effect == null ? -1 : liquid.effect.id);
        }
    }
}
