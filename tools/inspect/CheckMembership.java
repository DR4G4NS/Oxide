import arc.Core;
import arc.Settings;
import java.io.DataInputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.net.Administration;
import mindustry.net.Administration.Config;

/** Compare admission and grants over four changes of server policy. */
public final class CheckMembership {
    public static void main(String[] args) throws Exception {
        Vars.headless = true;
        Core.settings = new Settings();
        Version.init();
        var admin = new Administration();
        for (int i = 0; i < 12; i++) {
            String user = "user-" + i;
            String client = "example-device-" + i;
            var profile = admin.getInfo(user);
            profile.adminUsid = client;
            if (i % 2 == 0) admin.adminPlayer(user, client);
            if (i % 3 != 0) admin.whitelist(user);
        }
        admin.setPlayerLimit(10);
        int checks = 0, granted = 0, allowed = 0;
        try (var in = new DataInputStream(Files.newInputStream(Path.of(args[0], "roles.bin")))) {
            for (int step = 0; step < 4; step++) {
                Config.whitelist.set(step == 1 || step == 2);
                for (int i = 0; i < 12; i++) {
                    String user = "user-" + i;
                    if (step == 2 && i % 4 == 0) admin.unAdminPlayer(user);
                    if (step == 2 && i % 4 == 1) admin.unwhitelist(user);
                    for (int device : new int[]{i, 12 + i}) {
                        String client = "example-device-" + device;
                        boolean isAdmin = admin.isAdmin(user, client);
                        boolean onList = admin.isWhitelisted(user, client);
                        boolean full = admin.getPlayerLimit() > 0 && 10 >= admin.getPlayerLimit() && !isAdmin;
                        if (in.readBoolean() != isAdmin || in.readBoolean() != onList || in.readBoolean() != full) {
                            throw new AssertionError("membership phase " + step + " user=" + user + " device=" + device);
                        }
                        if (isAdmin) granted++;
                        if (onList) allowed++;
                        checks += 3;
                    }
                }
            }
            if (in.read() != -1) throw new AssertionError("extra role data");
        }
        // The console binds a deliberate reassignment to the selected live
        // device. Validate both orders of the two numeric connection IDs.
        int handoffs = 0;
        Config.whitelist.set(true);
        try (var in = new DataInputStream(Files.newInputStream(Path.of(args[0], "handoff.bin")))) {
            for (int order = 0; order < 2; order++) {
                String user = "handoff-" + order;
                String[] devices = {"first", "second"};
                admin.adminPlayer(user, devices[0]);
                for (String device : devices) {
                    if (in.readBoolean() != admin.isAdmin(user, device))
                        throw new AssertionError("initial grant for " + user);
                }
                admin.adminPlayer(user, devices[1]);
                admin.whitelist(user);
                for (String device : devices) {
                    if (in.readBoolean() != admin.isAdmin(user, device)
                            || in.readBoolean() != admin.isWhitelisted(user, device))
                        throw new AssertionError("new grant for " + user);
                }
                handoffs++;
            }
            if (in.read() != -1) throw new AssertionError("extra handoff data");
        }
        System.out.println("OK membership build=" + Version.buildString()
            + " checks=" + checks + " granted=" + granted + " allowed=" + allowed + " handoffs=" + handoffs);
    }
}
