import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;

/** Initialized values for carried stacks, generators and building destruction. */
public final class ExportItemStats {
    public static void main(String[] args) {
        arc.util.Log.logger = (level, text) -> {};
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\texplosiveness\tflammability\tradioactivity\tcharge\thardness\tcost\thealth_scaling\tlow_priority\tbuildable\tserpulo\terekir\tsun\tremoved");
        for (var item : Vars.content.items()) {
            System.out.printf(java.util.Locale.ROOT, "%d\t%s\t%s\t%s\t%s\t%d\t%s\t%s\t%b\t%b\t%b\t%b\t%b\t%b%n",
                item.id, item.explosiveness, item.flammability, item.radioactivity,
                item.charge, item.hardness, item.cost, item.healthScaling, item.lowPriority, item.buildable,
                item.isOnPlanet(mindustry.content.Planets.serpulo), item.isOnPlanet(mindustry.content.Planets.erekir),
                item.isOnPlanet(mindustry.content.Planets.sun), item.removed);
        }
    }
}
