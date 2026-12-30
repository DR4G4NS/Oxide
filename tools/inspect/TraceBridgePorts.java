import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.content.Items;
import mindustry.content.Liquids;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.world.blocks.distribution.ItemBridge.ItemBridgeBuild;

/** A remote bridge approaches from the north. The adjacent northern
 * outlet touches the receiver with a corner of its two-tile footprint. */
final class TraceBridgePorts {
    static final int[][] layouts = {{1,0,2,3}, {2,3,1,0}, {0,3,1,2}, {3,2,1,0}};

    static Building port(int i, boolean liquid) {
        int[] delta = CheckRouting.small[i];
        var tile = Vars.world.tile(16 + delta[0] - (i == 1 ? 1 : 0), 16 + delta[1]);
        var type = liquid ? (i == 1 ? Blocks.liquidContainer : Blocks.liquidRouter)
                          : (i == 1 ? Blocks.distributor : Blocks.router);
        tile.setBlock(type, Team.sharded, 0);
        return tile.build;
    }

    static String record(Path root) throws IOException {
        int steps = 0, snapshots = 0, incoming = 0;
        try (var out = new DataOutputStream(new BufferedOutputStream(
                Files.newOutputStream(root.resolve("bridge-ports.bin"))))) {
            for (int id : new int[]{262,263,293,294}) {
                boolean liquid = id >= 293;
                for (int variant = 0; variant < layouts.length; variant++) {
                    Vars.world.resize(32, 32).fill();
                    Time.delta = 1f;
                    Time.time = 0f;
                    Time.setInternalTime(0f);
                    var ports = new Building[4];
                    var order = layouts[variant];
                    ItemBridgeBuild receiver = null;
                    for (int i = 0; i <= 4; i++) {
                        if (i == Math.min(4, 2 * variant)) receiver = CheckBridges.place(id, 16, 16);
                        if (i < 4) ports[order[i]] = port(order[i], liquid);
                    }
                    var sender = CheckBridges.place(id, 16, 20);
                    for (var p : ports) out.writeInt(System.identityHashCode(p));
                    CheckProximity.order(out, receiver, ports);
                    for (int tick = 1; tick <= 480; tick++) {
                        steps++;
                        Time.time = tick;
                        Time.setInternalTime(tick);
                        boolean linked = tick <= 140 || (tick > 220 && tick <= 300) || tick > 360;
                        sender.link = linked ? receiver.pos() : -1;
                        if (sender.power != null) sender.power.status = 1f;
                        if (receiver.power != null) receiver.power.status = 1f;
                        sender.update();
                        for (int i = 0; i < 4; i++) {
                            boolean full = i != 1 && (tick % 8 == 1 || (tick + 7 * i) % 19 < 4);
                            var p = ports[i];
                            if (liquid) {
                                p.liquids.set(Liquids.cryofluid, full ? p.block.liquidCapacity : 0f);
                            } else {
                                if (p.items.any()) p.removeStack(p.items.first(), 1);
                                if (full) p.handleItem(receiver, Items.graphite);
                            }
                        }
                        if (liquid) receiver.liquids.set(Liquids.cryofluid, 8f);
                        else receiver.items.set(Items.copper, 1);
                        receiver.update();
                        if (receiver.incoming.contains(sender.pos()) != linked) throw new AssertionError("stale link");
                        if (linked) incoming++;
                        for (var b : new Building[]{receiver, ports[0], ports[1], ports[2], ports[3]}) {
                            out.writeFloat(liquid ? b.liquids.get(Liquids.cryofluid) : b.items.get(Items.copper));
                        }
                        if (tick % 120 == 0) {
                            var bytes = CheckProximity.body(receiver, false);
                            out.writeInt(bytes.length);
                            out.write(bytes);
                            snapshots++;
                        }
                    }
                }
            }
        }
        return " bridgeSteps=" + steps + " bridgeSyncs=" + snapshots + " incoming=" + incoming;
    }
}
