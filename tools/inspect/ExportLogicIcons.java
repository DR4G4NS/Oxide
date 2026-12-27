import java.util.TreeMap;
import mindustry.gen.Iconc;

/** Headless UI.formatIcons substitutions. Only names and code points. */
public final class ExportLogicIcons {
    public static void main(String[] args) {
        var entries = new TreeMap<String, Integer>();
        for (var e : Iconc.codes) entries.put(e.key, e.value);
        System.out.println("# name\tcode_point");
        entries.forEach((token, code) -> System.out.println(token + "\t" + code));
    }
}
