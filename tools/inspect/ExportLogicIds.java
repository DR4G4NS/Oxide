import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.ctype.Content;
import mindustry.logic.GlobalVars;

/** Public lookup table, including holes left by removed content. */
public final class ExportLogicIds {
    public static void main(String[] args) {
        arc.util.Log.logger = (level, text) -> {};
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Core.files = new arc.mock.MockFiles();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new mindustry.core.GameState();
        Vars.content.init();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        System.out.println("# kind\tlogic_id\tcontent_id");
        for (var kind : GlobalVars.writableLookableContent) {
            int count = Vars.logicVars.get("@" + kind.name() + "Count").numi();
            if (count < 1) throw new AssertionError("No entries for " + kind);
            for (int i = 0; i < count; ++i) {
                var entry = (Content) Vars.logicVars.lookupContent(kind, i);
                System.out.println(kind + "\t" + i + "\t" + (entry == null ? -1 : entry.id));
            }
        }
    }
}
