import arc.math.*;
import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Liquids;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.world.blocks.production.Incinerator.IncineratorBuild;

/** Admission, disposal and sync of both incinerator types during power changes. */
public final class CheckDisposal {
    static final int pos = 17 << 16 | 14;
    static int tick, block, items, liquids, snapshots, errors;

    static void check(String field, float rust, float jar) {
        if (Float.floatToIntBits(rust) != Float.floatToIntBits(jar) && errors++ < 10) {
            System.err.println(field + " block=" + block + " tick=" + tick + " Rust=" + rust + " JAR=" + jar);
        }
    }

    static Building body(Building b, DataInputStream in) throws Exception {
        var rust = in.readNBytes(in.readInt());
        var buf = new ByteArrayOutputStream();
        b.writeSync(Writes.get(new DataOutputStream(buf)));
        if (!Arrays.equals(buf.toByteArray(), rust)) {
            if (errors++ < 10) {
                var fmt = HexFormat.of();
                System.err.println(b.block + " tick=" + tick + " Rust=" + fmt.formatHex(rust)
                    + " JAR=" + fmt.formatHex(buf.toByteArray()));
            }
        }
        if (tick % 120 != 0) return b;
        if (tick == 360) {
            b.tile.setAir();
            b = CheckPads.place(pos, block);
        }
        var bytes = new DataInputStream(new ByteArrayInputStream(rust));
        b.readSync(Reads.get(bytes), b.version());
        if (bytes.available() != 0) throw new AssertionError("trailing bytes");
        snapshots++;
        return b;
    }

    static void run(DataInputStream in) throws Exception {
        CheckShipping.init();
        Vars.state.rules.sector = null;
        var b = CheckPads.place(pos, block);
        var source = CheckPads.place(pos - 65536, 286);
        Mathf.rand.setSeed(7855);
        for (tick = 1; tick <= 720; tick++) {
            Time.delta = in.readFloat();
            Time.time += Time.delta;
            Time.setInternalTime(Time.time);
            float power = in.readFloat(), slag = in.readFloat();
            Vars.state.rules.teams.get(Team.sharded).cheat = in.readBoolean();
            b.enabled = in.readBoolean();
            if (in.readBoolean()) b.applyBoost(1.75f, 40);
            if (b.power == null) b.liquids.set(Liquids.slag, slag);
            else b.power.status = power;
            b.update();

            var item = Vars.content.item(tick % 22);
            var liquid = Vars.content.liquid(tick % 11);
            boolean accepted = b.acceptItem(source, item);
            check("item", in.readBoolean() ? 1 : 0, accepted ? 1 : 0);
            if (accepted) {
                b.handleItem(source, item);
                items++;
            }
            float moved = b.acceptLiquid(source, liquid) ? 1.25f : 0f;
            check("liquid", in.readFloat(), moved);
            if (moved > 0) {
                b.handleLiquid(source, liquid, moved);
                liquids++;
            }
            check("heat", in.readFloat(), b instanceof IncineratorBuild h ? h.heat : 0);
            // With an empty slag tank the zero-rate consumer gives NaN.
            // Java serializes that efficiency as zero.
            check("efficiency", in.readFloat(), Float.isFinite(b.efficiency) ? b.efficiency : 0);
            long next = new Rand(Mathf.rand.seed0, Mathf.rand.seed1).nextLong();
            if (in.readLong() != next && errors++ < 10) {
                System.err.println("random stream differs at " + block + " tick=" + tick);
            }
            b = body(b, in);
        }
    }

    public static void main(String[] args) throws Exception {
        Path folder = Path.of(args[0]);
        CheckRoundState.init(folder);
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(folder.resolve("disposal.bin"))))) {
            for (int id : new int[]{198, 209}) {
                block = id;
                run(in);
            }
            if (in.read() != -1 || errors > 0) throw new AssertionError("incinerator mismatches " + errors);
        }
        System.out.println("OK disposal build=" + Version.buildString() + " ticks=1440 snapshots=" + snapshots
            + " items=" + items + " liquids=" + liquids);
    }
}
