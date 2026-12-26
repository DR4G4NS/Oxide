import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.ctype.ContentType;

/** Ordinal and exclusive ID bounds for the vanilla TypeIO Content reference. */
public final class ExportContentCounts {
    public static void main(String[] args) {
        arc.util.Log.logger = (level, text) -> {};
        Vars.headless = true;
        arc.Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# ordinal\tname\tcount");
        for (ContentType type : ContentType.all) {
            System.out.println(type.ordinal() + "\t" + type + "\t" + Vars.content.getBy(type).size);
        }
    }
}
