import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.content.Liquids;
import mindustry.world.blocks.sandbox.LiquidSource.LiquidSourceBuild;
import mindustry.world.blocks.production.Pump.PumpBuild;
import mindustry.world.blocks.production.SolidPump;

/** Give each source a known volume. Partial and blocked outlets
 * isolate the transfer order from extraction, fuel and power timers. */
final class TraceFluidPorts {
    static String record(Path root) throws IOException {
        int steps = 0, snapshots = 0;
        try (var out = new DataOutputStream(new BufferedOutputStream(
                Files.newOutputStream(root.resolve("fluid-ports.bin"))))) {
            for (int id : new int[]{283,284,285,295,329,331,320,322,324,409,414}) {
                var block = Vars.content.block(id);
                for (int variant = 0; variant < CheckProximity.layouts.length; variant++) {
                    int floor = id >= 320 ? 33 : 21;
                    var layout = CheckProximity.arrange(block, Blocks.liquidRouter, variant, floor, 0);
                    var ports = layout.ports();
                    var source = layout.source();
                    var fluid = block instanceof SolidPump s ? s.result :
                        source instanceof PumpBuild pump ? pump.liquidDrop :
                        id == 324 ? Liquids.neoplasm : Liquids.water;
                    if (source instanceof LiquidSourceBuild generator) generator.source = fluid;
                    if (fluid == null) throw new AssertionError("missing output " + block);
                    layout.write(out, fluid.id);
                    for (int tick = 1; tick <= 480; tick++) {
                        Time.time = tick;
                        Time.setInternalTime(tick);
                        steps++;
                        for (int i = 0; i < 4; i++) {
                            var p = ports[i];
                            float filled = tick % 64 < 8 ? 1f : ((tick + i * 7) % 17) / 16f;
                            // A liquid source holds 10,000 units. One nearly full receiver
                            // exposes the head lost after supplying its smaller neighbours.
                            if (id == 414 && tick % 64 >= 8 && i == tick % 4) filled = 63f / 64f;
                            p.liquids.set(fluid, filled * p.block.liquidCapacity);
                        }
                        if (source.power != null) source.power.status = id == 320 || id == 322 || id == 324 ? 0.375f : 1f;
                        // A full neoplasia reactor explodes when no outlet accepts its waste.
                        source.liquids.set(fluid, id == 324 ? block.liquidCapacity / 2f : block.liquidCapacity);
                        source.update();
                        out.writeFloat(source.liquids.get(fluid));
                        for (var p : ports) out.writeFloat(p.liquids.get(fluid));
                        if (tick % 120 == 0) {
                            var body = CheckProximity.body(source, false);
                            out.writeInt(body.length);
                            out.write(body);
                            snapshots++;
                        }
                    }
                }
            }
        }
        return " fluidSteps=" + steps + " fluidSyncs=" + snapshots;
    }
}
