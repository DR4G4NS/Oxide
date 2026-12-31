import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.content.Items;
import mindustry.world.blocks.production.*;
import mindustry.world.blocks.distribution.StackConveyor.StackConveyorBuild;
import mindustry.world.blocks.sandbox.ItemSource.ItemSourceBuild;

/** A fresh stock on each turn isolates distribution from extraction
 * and transport. Only the source building receives an update. */
final class TraceItemPorts {
    static String record(Path root) throws IOException {
        int steps = 0, snapshots = 0, sent = 0;
        try (var out = new DataOutputStream(new BufferedOutputStream(Files.newOutputStream(root.resolve("item-ports.bin"))))) {
            for (int id : new int[]{193,194,325,326,327,328,333,334,335,336,337,338,259,271,282,409,412}) {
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
                    if (source instanceof ItemSourceBuild generator) generator.outputItem = item;
                    if (source instanceof StackConveyorBuild stack && stack.state != 2) {
                        throw new AssertionError("stack terminal " + stack.state);
                    }
                    layout.write(out, item.id);
                    int initial = sent;
                    for (int tick = 1; tick <= 480; tick++) {
                        Time.time = tick;
                        Time.setInternalTime(tick);
                        for (int i = 0; i < 4; i++) {
                            var p = ports[i];
                            if (p instanceof StackConveyorBuild) continue;
                            if (p.items.any()) p.removeStack(p.items.first(), 1);
                            if (tick % 80 < 12 || (tick + 13 * i) % 53 <= 9) p.items.set(Items.coal, 1);
                        }
                        if (source.power != null) source.power.status = 1f;
                        if (source instanceof StackConveyorBuild stack) {
                            stack.link = ports[2].pos();
                            stack.cooldown = 0f;
                        }
                        // When there is enough for every port, an incorrect
                        // order can leave the final inventories unchanged.
                        int start = (id == 259 || id == 409) && tick % 2 == 1 ? 1 : block.itemCapacity;
                        if (!(source instanceof ItemSourceBuild)) source.items.set(item, start);
                        source.update();
                        int mask = 0;
                        for (int i = 0; i < 4; i++) {
                            if (ports[i].items.has(item)) mask |= 1 << i;
                        }
                        if (!(source instanceof ItemSourceBuild) && Integer.bitCount(mask) + source.items.total() != start) {
                            throw new AssertionError("unexpected stock " + block + " at " + tick);
                        }
                        out.writeByte(mask);
                        sent += Integer.bitCount(mask);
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
        return " itemSteps=" + steps + " itemSyncs=" + snapshots + " itemSent=" + sent;
    }
}
