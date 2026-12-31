import java.io.*;
import java.nio.file.*;
import java.util.concurrent.*;
import mindustry.Vars;
import mindustry.async.PhysicsProcess;
import mindustry.core.Version;

/** Run the two-carrier combats with the asynchronous body solver enabled.
 * Wait for the old worker before modifying the 160.5 layer in place. */
public final class CheckWreckContacts {
    private static void barrier() throws Exception {
        Vars.mainExecutor.submit(() -> {}).get(5, TimeUnit.SECONDS);
    }

    static void reset() throws Exception {
        barrier();
        Vars.unitPhysics = new PhysicsProcess();
        Vars.unitPhysics.init();
        CheckPhysics.seed();
    }

    static void beforeArrival() throws Exception {
        if (Version.build == 160 && Version.revision == 5) barrier();
    }

    public static void main(String[] args) throws Exception {
        CheckWreckCombat.init();
        var file = Path.of(args[0], "duel-contacts-" + Version.buildString() + ".bin");
        Vars.mainExecutor = Executors.newSingleThreadExecutor();
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))) {
            for (int i = 32; i < 128; i++) {
                CheckWreckCombat.layout = i;
                CheckWreckCombat.run(in, true);
            }
            if (in.read() != -1) throw new AssertionError("trailing contact data");
            barrier();
        } finally {
            Vars.mainExecutor.shutdownNow();
        }
        CheckWreckCombat.summary("wreck contacts");
    }
}
