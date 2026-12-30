import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.content.Items;
import mindustry.world.blocks.production.*;

/** A full input on each turn isolates stored output from the time to
 * mine another item. Only the source building receives an update. */
final class TraceMinePorts {
    static String record(Path root) throws IOException {
        int steps = 0, snapshots = 0, sent = 0;
        try (var out = new DataOutputStream(new BufferedOutputStream(Files.newOutputStream(root.resolve("mine-ports.bin"))))) {
            for (int id : new int[]{193,194,325,326,327,328,333,334,335,336,337,338}) {
                var block = Vars.content.block(id);
                var item = block instanceof WallCrafter wall ? wall.output : Items.copper;
                for (int variant = 0; variant < CheckProximity.layouts.length; variant++) {
                    var layout = CheckProximity.arrange(block, Blocks.router, variant, 33, 167);
                    var ports = layout.ports();
                    var source = layout.source();
                    source.onProximityUpdate();
                    if (source instanceof Drill.DrillBuild drill && drill.dominantItem != Items.copper) {
                        throw new AssertionError("wrong ore " + block);
                    }
                    layout.write(out, item.id);
                    int initial = sent;
                    for (int tick = 1; tick <= 480; tick++) {
                        Time.time = tick;
                        Time.setInternalTime(tick);
                        for (int i = 0; i < 4; i++) {
                            var p = ports[i];
                            if (p.items.any()) p.removeStack(p.items.first(), 1);
                            if (tick % 80 < 12 || (tick + 13 * i) % 53 <= 9) p.items.set(Items.coal, 1);
                        }
                        if (source.power != null) source.power.status = 1f;
                        source.items.set(item, block.itemCapacity);
                        source.update();
                        int mask = 0;
                        for (int i = 0; i < 4; i++) {
                            if (ports[i].items.has(item)) mask |= 1 << i;
                        }
                        if (Integer.bitCount(mask) + source.items.total() != block.itemCapacity) {
                            throw new AssertionError("unexpected stock " + block + " at " + tick);
                        }
                        out.writeByte(mask);
                        if (mask != 0) sent++;
                        steps++;
                        if (tick % 120 == 0) {
                            var body = CheckProximity.body(source, false);
                            out.writeInt(body.length);
                            out.write(body);
                            snapshots++;
                        }
                    }
                    if (sent - initial < 5) throw new AssertionError("too few deliveries " + block);
                }
            }
        }
        return " mineSteps=" + steps + " mineSyncs=" + snapshots + " mineSent=" + sent;
    }
}
