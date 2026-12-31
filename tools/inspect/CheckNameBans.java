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

    static void cases(Path path, Administration admin, int count, int comparisons, int matches,
                      int expectedOverruns, int expectedFallbacks)
            throws IOException {
        int overruns = 0, fallbackMatches = 0;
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
                    boolean actual;
                    try {
                        actual = admin.isNameBanned(name);
                    } catch (StringIndexOutOfBoundsException ex) {
                        // On Java 17 CIBackRef may read past the name when a
                        // group contains a surrogate pair. Pin those failures
                        // separately. In these cases changing the case flag
                        // cannot affect the characters in the repeated span.
                        if (expectedOverruns == 0
                            || name.codePoints().noneMatch(Character::isSupplementaryCodePoint)
                            || java.util.Arrays.stream(ex.getStackTrace()).noneMatch(frame ->
                                frame.getClassName().equals("java.util.regex.Pattern$CIBackRef"))) {
                            throw ex;
                        }
                        boolean fallback = java.util.regex.Pattern.compile(pattern).matcher(name).find();
                        if (expected != fallback)
                            throw new AssertionError("supplementary fallback " + pattern + " on " + name);
                        overruns++;
                        if (fallback) fallbackMatches++;
                        continue;
                    }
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
        if (overruns != expectedOverruns || fallbackMatches != expectedFallbacks)
            throw new AssertionError(overruns + " CIBackRef overreads, " + fallbackMatches + " fallback matches");
        if (patterns != count || checks != comparisons || matched != matches || differences != 0)
            throw new AssertionError(patterns + " patterns, " + checks + " checks, " + matched
                + " matches, " + differences + " pattern mismatches");
        System.out.println("OK pattern classes=" + patterns + " checks=" + checks + " matches=" + matched
            + " overruns=" + overruns + " supplementalMatches=" + fallbackMatches);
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
        cases(Path.of(args[0], "patterns.bin"), admin, 285, 74955, 11916, 0, 0);
        cases(Path.of(args[0], "references.bin"), admin, 48, 15840, 379, 0, 0);
        cases(Path.of(args[0], "assertions.bin"), admin, 80, 26346, 2544, 54, 11);
        boolean exhaustive = "1".equals(System.getenv("OXIDE_EXHAUSTIVE_NAMES"));
        int windows = exhaustive ? 1780 : 80;
        cases(Path.of(args[0], "windows.bin"), admin, windows, windows * 100, exhaustive ? 66951 : 278, 0, 0);
        int rejected = 0;
        try (var in = new DataInputStream(Files.newInputStream(Path.of(args[0], "invalid-windows.bin")))) {
            while (in.available() > 0) {
                String pattern = text(in);
                admin.bannedNames.clear();
                try {
                    admin.addNameBan(pattern);
                    throw new AssertionError("accepted invalid lookbehind " + pattern);
                } catch (java.util.regex.PatternSyntaxException ex) {
                    if (!ex.getDescription().contains("Look-behind")) throw ex;
                    rejected++;
                }
            }
        }
        if (rejected != 80) throw new AssertionError("rejected " + rejected + " invalid lookbehinds");
        System.out.println("OK lookbehind accepted=" + windows + " rejected=" + rejected);
        System.out.println("OK name bans build=" + Version.buildString()
            + " checks=" + checked + " banned=" + matched);
    }
}
