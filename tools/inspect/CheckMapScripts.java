import arc.Core;
import arc.files.Fi;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.io.*;
import mindustry.logic.GlobalVars;

/** Compare the native result of map generation with Rust's new-match save. */
public final class CheckMapScripts {
    public static void main(String[] args) throws Exception {
        Path root = Path.of(args[0]);
        Version.init();
        Core.files = new arc.mock.MockFiles();
        mindustry.graphics.CacheLayer.init();
        CheckWorldSave.setup(root);
        Vars.mods = new mindustry.mod.Mods();
        Vars.netClient = new NetClient();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        Vars.player = null; // There is no local player on a dedicated server.
        int failures = 0, total = 0, structures = 0;
        for (int n = 0; n < 6; n++) {
            Fi input = new Fi(root.resolve("script-" + n + ".msav").toFile());
            var map = MapIO.createMap(input, false);
            SaveIO.load(input, Vars.world.new FilterContext(map));
            int size = Vars.world.width() * Vars.world.height();
            long[] terrain = new long[size], buildings = new long[size];
            for (var t : Vars.world.tiles) {
                terrain[t.array()] = CheckCatalog.terrain(t);
                buildings[t.array()] = CheckCatalog.building(t);
                if (t.build != null) structures++;
            }
            CheckWorldSave.load(root.resolve("script-" + n + ".save"));
            if (Vars.world.width() * Vars.world.height() != size) throw new AssertionError("dimensions");
            for (var t : Vars.world.tiles) {
                total++;
                if (terrain[t.array()] != CheckCatalog.terrain(t) || buildings[t.array()] != CheckCatalog.building(t)) {
                    if (failures++ < 12)
                        System.err.printf("case %d at %d,%d JAR %x/%x vs Oxide %x/%x%n",n,t.x,t.y,
                            terrain[t.array()],buildings[t.array()],CheckCatalog.terrain(t),CheckCatalog.building(t));
                }
            }
        }
        if (failures != 0 || structures != 1) throw new AssertionError(failures + " differences, buildings " + structures);
        System.out.println("OK map scripts build=" + Version.buildString() + " cases=6 cells=" + total);
    }
}
