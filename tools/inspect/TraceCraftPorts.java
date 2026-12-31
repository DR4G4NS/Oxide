import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.content.Items;
import mindustry.game.Team;
import mindustry.world.blocks.distribution.Router.RouterBuild;
import mindustry.world.blocks.production.GenericCrafter.GenericCrafterBuild;

/** Sample both freshly crafted items and periodic transfers from storage.
 * Identity hashes are recorded before observing the resulting order. */
final class TraceCraftPorts {
    static int port(int variant, int offset) {
        return variant < 3 ? (offset + 1) % 8 : 7 - offset;
    }

    static RouterBuild place(int i) {
        int[] p = CheckRouting.large[i];
        return CheckProximity.place(Blocks.router.id, p[0], p[1]);
    }

    static String record(Path dir) throws IOException {
        int ticks = 0, snapshots = 0, delivered = 0;
        try (var out = new DataOutputStream(new BufferedOutputStream(
                Files.newOutputStream(dir.resolve("craft-ports.bin"))))) {
            for (int variant = 0; variant < 6; variant++) {
                var ports = new RouterBuild[8];
                GenericCrafterBuild center = null;
                for (int phase = 0; phase < 2; phase++) {
                    byte[] saved = phase == 0 ? null : CheckProximity.body(center, true);
                    Vars.world.resize(32, 32).fill();
                    if (saved != null) Vars.world.beginMapLoad();
                    Time.delta = 1f;
                    Time.time = 0f;
                    Time.setInternalTime(0f);
                    for (int i = 0; i <= 8; i++) {
                        if (i == variant % 3 * 4) {
                            var tile = Vars.world.tile(16, 16);
                            tile.setBlock(Blocks.siliconSmelter, Team.sharded, 0);
                            center = (GenericCrafterBuild)tile.build;
                        }
                        if (i < 8) {
                            int j = port(variant, i);
                            ports[j] = place(j);
                        }
                    }
                    if (saved != null) {
                        var in = new DataInputStream(new ByteArrayInputStream(saved));
                        center.readAll(Reads.get(in), center.version());
                        if (in.read() != -1) throw new AssertionError("smelter save");
                        Vars.world.endMapLoad();
                    }
                    for (var p : ports) out.writeInt(System.identityHashCode(p));
                    CheckProximity.order(out, center, ports);
                    for (int tick = 1; tick <= 480; tick++) {
                        ticks++;
                        Time.time = tick;
                        Time.setInternalTime(tick);
                        if (tick == 160) {
                            int j = port(variant, 0);
                            ports[j].tile.setAir();
                            ports[j] = place(j);
                            out.writeInt(System.identityHashCode(ports[j]));
                            CheckProximity.order(out, center, ports);
                        }
                        for (int i = 0; i < 8; i++) {
                            var p = ports[i];
                            if (p.items.any()) p.removeStack(p.items.first(), 1);
                            if (tick % 80 < 10 || (tick + 13 * i) % 53 <= 9) {
                                p.handleItem(center, Items.graphite);
                            }
                        }
                        center.items.set(Items.coal, 10);
                        center.items.set(Items.sand, 10);
                        if (tick % 64 == 1) center.items.set(Items.silicon, 7);
                        center.power.status = 1f;
                        center.update();
                        int mask = 0;
                        for (int i = 0; i < 8; i++) {
                            if (ports[i].items.has(Items.silicon)) mask |= 1 << i;
                        }
                        out.writeByte(mask);
                        out.writeByte(center.items.get(Items.silicon));
                        delivered += Integer.bitCount(mask);
                        if (tick % 120 == 0) {
                            var bytes = CheckProximity.body(center, false);
                            out.writeInt(bytes.length);
                            out.write(bytes);
                            snapshots++;
                        }
                    }
                }
            }
        }
        return " smelterTicks=" + ticks + " smelterSyncs=" + snapshots + " delivered=" + delivered;
    }
}
