import arc.util.Time;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.gen.Building;
import mindustry.world.blocks.power.BeamNode.BeamNodeBuild;

/** Verify each ray independently. An explicit laser can connect the
 * same power graphs through a different path. */
public final class CheckPowerRays {
    static int layouts, ticks, changes, errors, snapshots, observations;
    static String where;
    static void check(boolean ok, String message) {
        if (!ok && errors++ < 15) System.err.println(where + " " + message);
    }

    static void sync(DataInputStream in, Building b) throws Exception {
        byte[] packet = in.readNBytes(in.readInt());
        var out = new ByteArrayOutputStream();
        b.writeSync(Writes.get(new DataOutputStream(out)));
        var hex = HexFormat.of();
        check(Arrays.equals(packet, out.toByteArray()),
            "body Rust=" + hex.formatHex(packet) + " JAR=" + hex.formatHex(out.toByteArray()));
        var bytes = new DataInputStream(new ByteArrayInputStream(packet));
        if (errors == 0) {
            b.readSync(Reads.get(bytes), b.version());
            check(bytes.available() == 0, "trailing body");
        }
        snapshots++;
    }

    static void layout(DataInputStream in) throws Exception {
        CheckShipping.init();
        Vars.state.rules.sector = null;
        Vars.world.setGenerating(false);
        int mode = in.readUnsignedByte();
        var devices = new Building[in.readUnsignedByte()];
        for (int i = 0; i < devices.length; i++) {
            devices[i] = CheckLiquidRouting.place(in.readInt(), Vars.content.block(in.readShort()), 0, 1);
        }
        if (mode == 1 || mode == 4) {
            var node = devices[5];
            node.configured(null, devices[0].pos());
            node.configured(null, devices[1].pos());
            if (node.power.links.size != 2) throw new AssertionError("setup links " + node.power.links);
        }
        var center = devices[0];
        for (int tick = 1; tick <= 480; tick++) {
            Time.time = tick;
            Time.setInternalTime(tick);
            where = center.block.name + " layout=" + mode + " tick=" + tick;
            if ((tick - 1) % 15 == 0) {
                int pos = in.readInt(), id = in.readShort(), team = in.readUnsignedByte();
                if (id == 0) Vars.world.tile(pos).setAir();
                else CheckLiquidRouting.place(pos, Vars.content.block(id), 0, team);
                changes++;
            }
            for (var b : devices) {
                if (b instanceof BeamNodeBuild beam) {
                    beam.updateConsumption();
                    if ((tick - 1) % 15 == 0) beam.updateDirections();
                }
            }
            for (var b : devices) {
                boolean linked = in.readBoolean();
                check(linked == (center.power.graph == b.power.graph),
                    b.block + " at " + b.pos() + " same graph Rust=" + linked);
                int[] links = new int[in.readUnsignedByte()];
                for (int j = 0; j < links.length; j++) links[j] = in.readInt();
                check(Arrays.equals(links, b.power.links.toArray()),
                    b.block + " at " + b.pos() + " Rust=" + Arrays.toString(links) + " JAR=" + b.power.links);
                observations++;
            }
            if (tick % 120 == 0) sync(in, center);
            ticks++;
        }
        layouts++;
    }

    public static void main(String[] args) throws Exception {
        var root = Path.of(args[0]);
        CheckRoundState.init(root);
        try (var in = CheckLiquidRouting.records(root.resolve("power-rays.bin"))) {
            while (in.available() > 0) layout(in);
        }
        if (errors != 0) throw new AssertionError("power ray differences " + errors);
        System.out.println("OK power rays build=" + Version.buildString() + " layouts=" + layouts
            + " changes=" + changes + " ticks=" + ticks + " observations=" + observations + " snapshots=" + snapshots);
    }
}
