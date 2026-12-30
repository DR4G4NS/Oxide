import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.world.blocks.production.Pump.PumpBuild;
import mindustry.world.blocks.production.SolidPump;

/** The pump starts full on every step. Partial and blocked outlets
 * isolate the transfer order from extraction, fuel and power timers. */
final class TracePumpPorts {
    static String record(Path root) throws IOException {
        int steps = 0, snapshots = 0;
        try (var out = new DataOutputStream(new BufferedOutputStream(
                Files.newOutputStream(root.resolve("pump-ports.bin"))))) {
            for (int id : new int[]{283,284,285,295,329,331}) {
                var block = Vars.content.block(id);
                for (int variant = 0; variant < CheckProximity.layouts.length; variant++) {
                    int floor = block instanceof SolidPump ? 33 : 21;
                    var layout = CheckProximity.arrange(block, Blocks.liquidRouter, variant, floor, 0);
                    var ports = layout.ports();
                    var pump = (PumpBuild)layout.source();
                    var fluid = block instanceof SolidPump s ? s.result : pump.liquidDrop;
                    if (fluid == null) throw new AssertionError("missing output " + block);
                    layout.write(out, fluid.id);
                    for (int tick = 1; tick <= 480; tick++) {
                        Time.time = tick;
                        Time.setInternalTime(tick);
                        steps++;
                        for (int i = 0; i < 4; i++) {
                            var p = ports[i];
                            float filled = tick % 64 < 8 ? 1f : ((tick + i * 7) % 17) / 16f;
                            p.liquids.set(fluid, filled * p.block.liquidCapacity);
                        }
                        if (pump.power != null) pump.power.status = 1f;
                        pump.liquids.set(fluid, block.liquidCapacity);
                        pump.update();
                        out.writeFloat(pump.liquids.get(fluid));
                        for (var p : ports) out.writeFloat(p.liquids.get(fluid));
                        if (tick % 120 == 0) {
                            var body = CheckProximity.body(pump, false);
                            out.writeInt(body.length);
                            out.write(body);
                            snapshots++;
                        }
                    }
                }
            }
        }
        return " pumpSteps=" + steps + " pumpSyncs=" + snapshots;
    }
}
