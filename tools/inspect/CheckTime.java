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
        System.out.println("OK clock build=" + Version.buildString() + " frames=" + frames + " globals=" + frames * names.length);
    }
}
