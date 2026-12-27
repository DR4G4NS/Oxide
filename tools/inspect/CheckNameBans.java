import arc.Core;
import arc.Settings;
import java.nio.file.Files;
import java.nio.file.Path;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.net.Administration;

/** Cross-check raw connection names before any normalization by the server. */
public final class CheckNameBans {
    public static void main(String[] args) throws Exception {
        Version.init();
        Vars.headless = true;
        Core.settings = new Settings();
        var admin = new Administration();
        int checked = 0, matched = 0, errors = 0;
        String current = null;
        for (String line : Files.readAllLines(Path.of(args[0], "names.tsv"))) {
            var cells = line.split("\t", -1);
            if (cells.length != 3) throw new AssertionError(line);
            if (!cells[0].equals(current)) {
                current = cells[0];
                admin.bannedNames.clear();
                admin.addNameBan(current);
            }
            boolean banned = admin.isNameBanned(cells[1]);
            if (banned != Boolean.parseBoolean(cells[2])) {
                System.err.println("pattern=" + current + " name=" + cells[1] + " JAR=" + banned);
                errors++;
            }
            checked++;
            if (banned) matched++;
        }
        if (errors > 0) throw new AssertionError(errors + " mismatches");
        System.out.println("OK name bans build=" + Version.buildString()
            + " checks=" + checked + " banned=" + matched);
    }
}
