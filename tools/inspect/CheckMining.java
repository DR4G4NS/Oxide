import arc.Core;
import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.*;
import mindustry.world.blocks.production.BeamDrill.BeamDrillBuild;

/** Compare the initialized client mining decisions and production with the server. */
public final class CheckMining {
    static void mineCases(Path dir) throws IOException {
        int cases = 0;
        try (var data = new DataInputStream(Files.newInputStream(dir.resolve("mine.bin")))) {
            int count = data.readInt();
            for (int i = 0; i < count; ++i) {
                int id = data.readShort();
                int floor = data.readShort(), overlay = data.readShort(), block = data.readShort();
                var tile = new Tile(6, 6, floor, overlay, block);
                var unit = Vars.content.unit(id).create(Team.sharded);
                unit.set(tile);
                var item = unit.getMineResult(tile);
                int result = item == null ? -1 : item.id;
                int expected = data.readShort();
                if (result != expected)
                    throw new AssertionError(unit.type.name + " at " + floor + "/" + overlay + "/" + block
                        + " Oxide=" + expected + " JAR=" + result);
                cases++;
            }
            if (data.read() != -1 || cases < 1000) throw new AssertionError("incomplete mine cases");
        }
        System.out.println("OK MinerComp floor, wall, tier and artificial blocks cases=" + cases);
    }

    static BeamDrillBuild drill(Block block, int x, int y) {
        var ore = Vars.world.tile(x + 2, y);
        ore.setBlock(Blocks.beryllicStoneWall);
        ore.setOverlay(Blocks.wallOreBeryllium);
        Vars.world.tile(x, y).setBlock(block, Team.sharded, 0);
        var drill = (BeamDrillBuild)Vars.world.build(x, y);
        drill.power.status = 1f;
        drill.updateProximity();
        drill.updateTile();
        return drill;
    }

    static void read(BeamDrillBuild drill, Path path, boolean save) throws Exception {
        var in = new DataInputStream(new ByteArrayInputStream(Files.readAllBytes(path)));
        if (save) {
            if (in.readInt() != in.available()) throw new AssertionError("chunk length");
            int revision = in.readUnsignedByte();
            if (revision != drill.version()) throw new AssertionError("revision " + revision);
            drill.readAll(Reads.get(in), (byte)revision);
        } else {
            drill.readSync(Reads.get(in), drill.version());
        }
        if (in.available() != 0) throw new AssertionError(path + " unread=" + in.available());
    }

    static void close(float rust, float java, String field) {
        if (!(Math.abs(rust - java) < 0.002f))
            throw new AssertionError(field + " Oxide=" + rust + " JAR=" + java);
    }

    static void compare(BeamDrillBuild rust, BeamDrillBuild java, String when) {
        close(rust.time, java.time, when + " time");
        close(rust.warmup, java.warmup, when + " warmup");
        close(rust.liquids.get(Liquids.hydrogen), java.liquids.get(Liquids.hydrogen), when + " H2");
        close(rust.liquids.get(Liquids.nitrogen), java.liquids.get(Liquids.nitrogen), when + " N2");
        close(rust.items.get(Items.beryllium), java.items.get(Items.beryllium), when + " ore");
    }

    static void compareDrill(Block block, int y, Path dir) throws Exception {
        var client = drill(block, 12, y);
        System.out.println(block.name + " liquidCapacity=" + block.liquidCapacity);
        client.liquids.add(Liquids.hydrogen, block == Blocks.plasmaBore ? 0.5f : 6f);
        if (block == Blocks.largePlasmaBore) client.liquids.add(Liquids.nitrogen, 8f);
        var expected = drill(block, 25, y);
        for (int tick = 1; tick <= 480; ++tick) {
            Time.delta = 1f;
            Time.time += 1f;
            client.updateConsumption();
            client.updateTile();
            if (tick == 1 || tick == 120 || tick == 160 || tick == 360 || tick == 480) {
                String label = block.id + "-" + tick;
                System.out.printf("%s t=%.5f warm=%.4f h=%.6f n=%.6f ore=%d%n", label, client.time,
                    client.warmup, client.liquids.get(Liquids.hydrogen), client.liquids.get(Liquids.nitrogen),
                    client.items.get(Items.beryllium));
                if (dir == null) continue;
                Path path = dir.resolve("beam-" + label + ".bin");
                read(expected, path, false);
                compare(expected, client, label);
                if (tick == 360) read(client, path, false);
                if (tick == 480) {
                    read(expected, dir.resolve("beam-" + block.id + ".save"), true);
                    compare(expected, client, "save " + label);
                }
            }
        }
    }

    public static void main(String[] args) throws Exception {
        Vars.headless = true;
        Core.app = new arc.mock.MockApplication();
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new GameState();
        Vars.content.init();
        Vars.world = new World();
        Vars.net = new Net(null);
        Vars.player = Player.create();
        Groups.init();
        Vars.indexer = new BlockIndexer();
        Vars.controlPath = new ControlPathfinder();
        Vars.pathfinder = new Pathfinder();
        Vars.world.resize(48,48).fill();
        Vars.world.beginMapLoad();
        Path dir = args.length > 0 ? Path.of(args[0]) : null;
        if (dir != null) mineCases(dir);
        compareDrill(Blocks.plasmaBore, 12, dir);
        compareDrill(Blocks.largePlasmaBore, 25, dir);
        if(dir != null) System.out.println("OK BeamDrill ticks=480 blocks=2 snapshot and save");
    }
}
