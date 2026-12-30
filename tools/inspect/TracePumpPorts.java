import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.world.Tile;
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
                int low = 16 - (block.size - 1) / 2, high = 16 + block.size / 2;
                int[][] coords = {{high + 1,16}, {16,high + 1}, {low - 1,16}, {16,low - 1}};
                for (int variant = 0; variant < TraceBridgePorts.layouts.length; variant++) {
                    Vars.world.resize(32, 32).fill();
                    int floor = block instanceof SolidPump ? 33 : 21;
                    for (int x = low; x <= high; x++) {
                        for (int y = low; y <= high; y++) {
                            Vars.world.tiles.set(x, y, new Tile(x, y, floor, 0, 0));
                        }
                    }
                    Time.delta = 1f;
                    Time.time = 0f;
                    Time.setInternalTime(0f);
                    var ports = new Building[4];
                    var order = TraceBridgePorts.layouts[variant];
                    var tile = Vars.world.tile(16,16);
                    for (int i = 0; i <= 4; i++) {
                        if (i == Math.min(4, 2 * variant)) tile.setBlock(block, Team.sharded, 0);
                        if (i < 4) {
                            int index = order[i];
                            var p = Vars.world.tile(coords[index][0], coords[index][1]);
                            p.setBlock(Blocks.liquidRouter, Team.sharded, 0);
                            ports[index] = p.build;
                        }
                    }
                    var pump = (PumpBuild)tile.build;
                    var fluid = block instanceof SolidPump s ? s.result : pump.liquidDrop;
                    if (fluid == null) throw new AssertionError("missing output " + block);
                    out.writeShort(fluid.id);
                    for (var p : ports) out.writeInt(System.identityHashCode(p));
                    CheckProximity.order(out, pump, ports);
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
