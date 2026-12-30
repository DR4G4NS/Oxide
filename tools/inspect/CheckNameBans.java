import arc.Core;
import arc.Settings;
import java.io.DataInputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.net.Administration;

/** Cross-check raw connection names before any normalization by the server. */
public final class CheckNameBans {
    static String text(DataInputStream in) throws IOException {
        return new String(in.readNBytes(in.readInt()), StandardCharsets.UTF_8);
    }

    static void cases(Path path, Administration admin, int count, int comparisons, int matches)
            throws IOException {
        int patterns = 0, checks = 0, matched = 0, differences = 0;
        try (var in = new DataInputStream(Files.newInputStream(path))) {
            String[] names = new String[in.readInt()];
            for (int i = 0; i < names.length; i++) names[i] = text(in);
            while (in.available() > 0) {
                String pattern = text(in);
                admin.bannedNames.clear();
                admin.addNameBan(pattern);
                patterns++;
                for (String name : names) {
                    boolean expected = in.readBoolean();
                    boolean actual = admin.isNameBanned(name);
                    if (expected != actual) {
                        if (differences < 36) {
                            System.err.println("pattern=" + pattern + " codepoints=" +
                                java.util.Arrays.toString(name.codePoints().toArray()) +
                                " JAR=" + actual);
                        }
                        differences++;
                    }
                    checks++;
                    if (actual) matched++;
                }
            }
        }
        if (patterns != count || checks != comparisons || matched != matches || differences != 0)
            throw new AssertionError(patterns + " patterns, " + checks + " checks, " + matched
                + " matches, " + differences + " pattern mismatches");
        System.out.println("OK pattern classes=" + patterns + " checks=" + checks + " matches=" + matched);
    }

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
        cases(Path.of(args[0], "patterns.bin"), admin, 285, 74955, 11916);
        cases(Path.of(args[0], "references.bin"), admin, 48, 15840, 379);
        System.out.println("OK name bans build=" + Version.buildString()
            + " checks=" + checked + " banned=" + matched);
    }
}
