import java.io.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.ResearchedCallPacket;
import mindustry.net.Net;

/** Unlock events precede status transitions. The technology list in
 * NetworkIO is separate, since status effects have no tech node. */
public final class CheckStatusDiscovery {
    static final List<ResearchedCallPacket> sent = new ArrayList<>();
    static int cases, packets;
    static String context;
    static void check(boolean ok, String label) {
        if (!ok) throw new AssertionError(context + " " + label);
    }

    static void capture() {
        Vars.net = new Net(null) {
            public boolean active() { return true; }
            public boolean server() { return true; }
            public boolean client() { return false; }
            public void send(Object message, boolean reliable) {
                if (message instanceof ResearchedCallPacket packet) {
                    check(reliable, "transport");
                    sent.add(packet);
                }
            }
        };
    }

    static void comparePackets(DataInputStream in, mindustry.ctype.UnlockableContent content) throws Exception {
        int count = in.readUnsignedByte();
        check(count == sent.size(), "Rust sent " + count + " JAR sent " + sent.size());
        for (var expected : sent) {
            var bytes = ByteBuffer.wrap(in.readNBytes(in.readUnsignedShort()));
            var server = Vars.net;
            Vars.net = CheckRoundState.recipient;
            var call = (ResearchedCallPacket)CheckRoundState.codec.read(bytes);
            Vars.net = server;
            call.handled();
            check(call.content == content && call.content == expected.content && !bytes.hasRemaining(),
                "wrong TypeIO reference");
            packets++;
        }
    }

    static void compare(DataInputStream in, int sample) throws Exception {
        Vars.state.rules.sector = switch (sample) {
            case 1 -> Planets.serpulo.sectors.get(170);
            case 2 -> Planets.erekir.sectors.get(10);
            default -> null;
        };
        var team = sample == 1 ? Team.crux : Team.sharded;
        for (var type : Vars.content.units()) {
            for (var effect : Vars.content.statusEffects()) {
                context = "sample=" + sample + " " + type.name + " " + effect.name;
                check(effect.techNode == null, "unexpected technology");
                effect.clearUnlock();
                var unit = type.create(team);
                sent.clear();
                unit.setDuration(effect, 0);
                check(sent.isEmpty(), "removal unlocked an effect");
                Runnable apply = () -> {
                    if (sample == 1) unit.apply(effect, 60f);
                    else unit.setDuration(effect, 60f);
                };
                apply.run();
                check(in.readBoolean() == new mindustry.game.MapObjectives.ResearchObjective(effect).update(),
                    "status objective");
                comparePackets(in, effect);
                sent.clear();
                apply.run();
                check(sent.isEmpty(), "repeat");
                cases++;
            }
        }
    }

    public static void main(String[] args) throws Exception {
        var root = Path.of(args[0]);
        CheckRoundState.init(root);
        capture();
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(root.resolve("status-discovery.bin"))))) {
            for (int sample = 0; sample < 3; sample++) compare(in, sample);
            check(in.read() == -1 && packets > 0, "trace");
        }
        System.out.println("OK status discovery build=" + Version.buildString() + " cases=" + cases + " packets=" + packets);
    }
}
