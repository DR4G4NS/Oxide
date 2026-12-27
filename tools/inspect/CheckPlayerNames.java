import arc.Core;
import arc.Settings;
import arc.util.Strings;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.NetServer;
import mindustry.core.Version;
import mindustry.net.Net;

/** Compare all three operations on connection names with the initialized headless server. */
public final class CheckPlayerNames {
    static String text(DataInputStream in) throws IOException {
        return new String(in.readNBytes(in.readInt()), StandardCharsets.UTF_8);
    }

    static String wire(String name) {
        return new String(name.getBytes(StandardCharsets.UTF_8), StandardCharsets.UTF_8);
    }

    public static void main(String[] args) throws Exception {
        Vars.headless = true;
        Core.app = new arc.mock.MockApplication();
        Core.settings = new Settings();
        Version.init();
        Vars.net = new Net(null);
        Vars.netServer = new NetServer();
        int rawLimit = Integer.MAX_VALUE;
        if (!Version.buildString().equals("160.5")) {
            var limit = NetServer.class.getDeclaredField("maxRawNameLength");
            limit.setAccessible(true);
            rawLimit = limit.getInt(null);
        }
        int total, failures = 0, sanitized = 0, colored = 0, limited = 0;
        try (var in = new DataInputStream(Files.newInputStream(Path.of(args[0], "display-" + Version.buildString() + ".bin")))) {
            total = in.readInt();
            for (int i = 0; i < total; i++) {
                String source = text(in);
                String raw = source.substring(0, Math.min(source.length(), rawLimit));
                String fixed = Vars.netServer.fixName(raw);
                String plain = Strings.stripColors(fixed);
                if (!source.equals(raw)) limited++;
                if (!source.equals(fixed)) sanitized++;
                if (!fixed.equals(plain)) colored++;
                for (String expected : new String[]{raw, fixed, plain, Strings.stripColors(plain)}) {
                    String actual = text(in);
                    if (!wire(expected).equals(actual)) {
                        failures++;
                        if (failures <= 12) System.err.println("case " + i + " input=" + source
                            + " JAR=" + wire(expected) + " Rust=" + actual);
                    }
                }
            }
            if (in.read() != -1) throw new AssertionError("extra names");
        }
        if (failures != 0) throw new AssertionError(failures + " mismatches");
        System.out.println("OK display names build=" + Version.buildString()
            + " cases=" + total + " fixed=" + sanitized + " colors=" + colored + " limited=" + limited);
    }
}
