import arc.Core;
import java.util.TreeMap;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.ctype.UnlockableContent;

/** Unlocked content in a dedicated server with fresh settings. */
public final class ExportUnlocks {
    public static void main(String[] args) {
        Vars.headless=true;
        arc.util.Log.logger=(level,text)->{};
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        var rows=new TreeMap<String,Boolean>();
        Vars.content.each(c->{
            if(c instanceof UnlockableContent u && Vars.content.byName(u.name)==u)rows.put(u.name,u.unlocked());
        });
        System.out.println("# name\tunlocked");
        rows.forEach((name,unlocked)->System.out.println(name+"\t"+unlocked));
    }
}
