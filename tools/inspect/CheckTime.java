import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.logic.GlobalVars;

/** Compare the engine clock, the float timers and native logic globals. */
public final class CheckTime {
    private static void same(int frame, String key, double rust, double java) {
        if (Double.doubleToLongBits(rust) != Double.doubleToLongBits(java)) {
            throw new AssertionError(key + " frame=" + frame + " Rust=" + rust + " JAR=" + java);
        }
    }

    private static final class Graphics extends arc.mock.MockGraphics {
        float seconds;

        @Override public float getDeltaTime() {
            return seconds;
        }
    }

    // The server installs its delta provider from setup(). The desktop
    // artifact omits that class but still exposes the engine's limit.
    private static java.lang.reflect.Method serverDelta() throws Exception {
        Class<?> server;
        try {
            server = Class.forName("mindustry.server.ServerControl", false, CheckTime.class.getClassLoader());
        } catch (ClassNotFoundException desktop) {
            return null;
        }
        for (var method : server.getDeclaredMethods()) {
            if (method.getName().startsWith("lambda$setup$") && method.getParameterCount() == 0
                && method.getReturnType() == float.class && java.lang.reflect.Modifier.isStatic(method.getModifiers())) {
                method.setAccessible(true);
                return method;
            }
        }
        throw new AssertionError("missing headless delta provider");
    }

    private static void random(Path dir) throws IOException {
        var result = new mindustry.logic.LVar("result");
        var argument = new mindustry.logic.LVar("scale");
        var instruction = new mindustry.logic.LExecutor.OpI(mindustry.logic.LogicOp.rand,
            argument, argument, result);
        var machines = new mindustry.logic.LExecutor[]{new mindustry.logic.LExecutor(),
            new mindustry.logic.LExecutor()};
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("logic-random.bin"))))) {
            for (int game = 0; game < 2; game++) {
                GlobalVars.rand.seed0 = in.readLong();
                GlobalVars.rand.seed1 = in.readLong();
                for (int i = 0; i < 2048; i++) {
                    argument.setnum(in.readDouble());
                    instruction.run(machines[i % 2]);
                    same(i, "rand", in.readDouble(), result.num());
                    if (i % 64 != 63) continue;
                    int tps = in.readUnsignedByte();
                    int bytes = in.readUnsignedShort();
                    var packet = new mindustry.gen.StateSnapshotCallPacket();
                    packet.read(arc.util.io.Reads.get(in), bytes);
                    packet.handled();
                    if (Byte.toUnsignedInt(packet.tps) != tps || packet.rand0 != GlobalVars.rand.seed0
                            || packet.rand1 != GlobalVars.rand.seed1 || packet.coreData.length + 37 != bytes)
                        throw new AssertionError("state snapshot mismatch at draw " + i);
                }
            }
            if (in.read() != -1) throw new AssertionError("extra random data");
        }
    }

    private static void digits(Path root) throws Exception {
        int checked = 0;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(root.resolve("digits.bin"))))) {
            for (int radix : new int[]{2, 10, 16}) {
                for (int value = 0; value <= Character.MAX_VALUE; value++) {
                    int expected = arc.util.Strings.parseInt(String.valueOf((char)value), radix, -1);
                    int actual = in.readByte();
                    if (actual != expected) throw new AssertionError("base " + radix + " code unit " + value +
                        " Rust=" + actual + " JAR=" + expected);
                    checked++;
                }
            }
            if (in.read() != -1) throw new AssertionError("extra digits");
        }
        System.out.println("OK Arc digits=" + checked);
    }

    private static void decimals(Path root) throws Exception {
        int read = 0, ticks = 0, literals = 0;
        var tags = new arc.struct.StringMap();
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(root.resolve("decimal.bin"))))) {
            while (in.available() > 0) {
                String value = in.readUTF();
                tags.put("tick", value);
                float fromMap = tags.getFloat("tick", Float.NaN);
                double fromLogic = arc.util.Strings.parseDouble(value, Double.NaN);
                float rustFloat = in.readFloat();
                double rustDouble = in.readDouble();
                // Oxide refuses non-finite clocks, including valid decimals
                // that overflow when converted to the saved float.
                if (!Float.isFinite(fromMap)) fromMap = Float.NaN;
                if (Float.floatToIntBits(fromMap) != Float.floatToIntBits(rustFloat) && ++ticks <= 4)
                    System.err.println("clock '" + value + "' Rust=" + rustFloat + " JAR=" + fromMap);
                if (Double.doubleToLongBits(fromLogic) != Double.doubleToLongBits(rustDouble) && ++literals <= 4)
                    System.err.println("decimal '" + value + "' Rust=" + rustDouble + " JAR=" + fromLogic);
                read++;
            }
        }
        if (read != 8237 || ticks != 0 || literals != 0)
            throw new AssertionError("tested=" + read + " clock differences=" + ticks + " decimal differences=" + literals);
        System.out.println("OK decimal clocks=" + read + " literals=" + read);
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckPathfinder.init(32, 32);
        Core.files = new arc.mock.MockFiles();
        Core.settings.put("locale", "en");
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        Vars.player = null; // Dedicated servers have no local player.
        var frame = new Graphics();
        Core.graphics = frame;
        var provider = serverDelta();
        String[] names = {"@tick", "@time", "@second", "@minute", "@waveTime"};
        int frames = 0;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0], "clock.bin"))))) {
            for (int game = 0; game < 4; game++) {
                Vars.state.tick = in.readDouble();
                Time.setInternalTime(Vars.state.tick);
                for (int step = 0; step < 4096; step++) {
                    frame.seconds = in.readFloat();
                    Time.delta = provider == null ? Math.min(frame.getDeltaTime() * 60f, Vars.maxDeltaServer)
                        : (Float)provider.invoke(null);
                    same(frames, "Time.delta", in.readFloat(), Time.delta);
                    Vars.state.wavetime = in.readFloat();
                    Vars.state.tick += frame.getDeltaTime() * 60f;
                    Time.update();
                    Vars.logicVars.update();
                    same(frames, "Time.time", in.readFloat(), Time.time);
                    same(frames, "Time.raw", in.readDouble(), Time.getInternalTime());
                    for (String name : names) {
                        same(frames, name, in.readDouble(), Vars.logicVars.get(name).num());
                    }
                    frames++;
                }
            }
            if (in.read() != -1) throw new AssertionError("trailing clock data");
        }
        random(Path.of(args[0]));
        decimals(Path.of(args[0]));
        digits(Path.of(args[0]));
        System.out.println("OK clock build=" + Version.buildString() + " frames=" + frames + " globals=" + frames * names.length
            + " draws=4096 snapshots=64");
    }
}
