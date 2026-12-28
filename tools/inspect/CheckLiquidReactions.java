import arc.math.*;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.gen.Building;

/** Move all ordered pairs of liquids through regular conduit updates. */
public final class CheckLiquidReactions {
    static final int start = 12 << 16 | 14, east = 1 << 16;
    static int ticks, layouts, snapshots, damage, steam, errors;
    static String where;

    static void check(String field, float rust, float jar) {
        if (Float.floatToIntBits(rust) != Float.floatToIntBits(jar) && errors++ < 10) {
            System.err.println(where + " " + field + " Rust=" + rust + " JAR=" + jar);
        }
    }

    static void fill(Building b, int id, float amount) {
        b.health = b.maxHealth;
        b.liquids.clear();
        b.liquids.set(Vars.content.liquid(id), amount);
    }

    static void compare(DataInputStream in, Building b, boolean sync, int tick) throws Exception {
        check(b.block.name + ".health", in.readFloat(), b.health);
        check(b.block.name + ".balance", in.readFloat(), b.liquids.currentAmount());
        if (sync) {
            CheckDucts.check(in, b, tick);
            snapshots++;
        }
    }

    static void scenario(DataInputStream in) throws Exception {
        int block = in.readShort(), layout = in.readUnsignedByte();
        CheckShipping.init();
        Vars.state.rules.sector = null;
        Vars.state.rules.blockHealthMultiplier = in.readFloat();
        Vars.world.setGenerating(false);
        var a = CheckLiquidRouting.place(start, Vars.content.block(block), 0, 1);
        if (layout == 4) CheckLiquidRouting.place(start + east, Vars.content.block(297), 0, 1);
        int target = start + (layout == 4 ? 2 : 1) * east;
        var b = CheckLiquidRouting.place(target, Vars.content.block(289), 0, layout == 5 ? 2 : 1);
        a.enabled = layout != 6;
        b.enabled = false;
        int count = in.readShort();
        Mathf.rand.setSeed(1876);
        for (int tick = 1; tick <= count; tick++) {
            Time.delta = in.readFloat();
            // Independent inputs always arrive at an open flow interval.
            Time.time = tick * 4f;
            Time.setInternalTime(Time.time);
            if (tick == 1 || layout != 8) {
                int send = in.readShort(), receive = in.readShort();
                fill(a, send, in.readFloat());
                fill(b, receive, in.readFloat());
            }
            where = a.block.name + " mode=" + layout + " t=" + tick + " "
                + a.liquids.current().name + " into " + b.liquids.current().name;
            float amount = a.liquids.currentAmount(), before = a.health;
            float downstream = b.liquids.currentAmount();
            a.update();
            b.update();
            if (a.health < before) damage++;
            if (a.liquids.currentAmount() < amount && b.liquids.currentAmount() == downstream) steam++;
            boolean sync = layout == 8 && tick % 120 == 0;
            compare(in, a, sync, tick);
            compare(in, b, sync, tick);
            if (in.readLong() != new Rand(Mathf.rand.seed0, Mathf.rand.seed1).nextLong() && errors++ < 10) {
                System.err.println(where + " random draw differs");
            }
            ticks++;
        }
        layouts++;
    }

    public static void main(String[] args) throws Exception {
        var dir = Path.of(args[0]);
        CheckRoundState.init(dir);
        try (var in = CheckLiquidRouting.records(dir.resolve("liquid-reactions.bin"))) {
            while (in.available() != 0) scenario(in);
        }
        if (errors > 0 || steam == 0 || damage == 0) throw new AssertionError("liquid contact mismatches " + errors);
        System.out.println("OK reactions build=" + Version.buildString() + " layouts=" + layouts + " ticks=" + ticks
            + " snapshots=" + snapshots + " damage=" + damage + " steam=" + steam);
    }
}
