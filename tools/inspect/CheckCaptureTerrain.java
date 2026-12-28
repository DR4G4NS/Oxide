import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.game.Team;
import mindustry.world.Tile;

/** Ask TeamData to process the loss after the dead core left its group. */
final class CheckCaptureTerrain {
    private static final int[] floors = {33, 148, 154, 154, 148};

    private static void edited(Path path) throws IOException {
        try (var in = new DataInputStream(Files.newInputStream(path.resolve("floor-index.bin")))) {
            for (boolean local : new boolean[]{false, true}) for (int seen = 0; seen < 4; seen++) {
                CheckDefeat.reset(false);
                arc.Events.clear();
                Vars.indexer = new mindustry.ai.BlockIndexer();
                arc.Events.fire(new mindustry.game.EventType.WorldLoadEvent());
                Vars.logic = new mindustry.core.Logic();
                Vars.state.rules.sector = Planets.serpulo.sectors.get(170);
                for (int i = 0; i < 2; i++) {
                    var type = (i == 0 ? Blocks.metalTiles12 : Blocks.metalTiles6).asFloor();
                    if ((seen & (1 << i)) != 0) {
                        var trigger = Vars.world.tile(80, 80+i);
                        trigger.setFloor(type);
                        trigger.setBlock(Blocks.copperWall, Team.sharded, 0);
                        trigger.setFloor(Vars.content.block(33).asFloor());
                    }
                    Vars.world.tile(38, 35+i).setFloor(type);
                }
                if (local) Team.crux.data().timeDestroy(38*8, 35*8, 64);
                else mindustry.core.Logic.sectorCapture();
                for (int pass = 0; pass < 2; pass++) for (int i = 0; i < 2; i++) {
                    int rust = in.readShort(), jar = Vars.world.tile(38, 35+i).floorID();
                    if (rust != jar) throw new AssertionError("local=" + local + " seen=" + seen +
                        " reload=" + pass + " offset=" + i + " Rust=" + rust + " JAR=" + jar);
                }
            }
            if (in.read() != -1) throw new AssertionError("trailing floor indices");
        }
    }

    static void check(Path path) throws Exception {
        int changed = 0, different = 0, cases = 0, ore = 0;
        // This is the final scenario. Isolate world loading from unrelated
        // background systems while keeping the official terrain index.
        arc.Events.clear();
        Vars.indexer = new mindustry.ai.BlockIndexer();
        try (var in = new DataInputStream(new BufferedInputStream(
                Files.newInputStream(path.resolve("sector-terrain.bin"))))) {
            while (in.available() > 0) {
                var destroyed = Vars.content.block(in.readShort());
                int origin = in.readInt();
                var surviving = Vars.content.block(in.readShort());
                int other = in.readInt();
                float radius = in.readFloat();
                int region = in.readUnsignedByte();
                CheckDefeat.reset(false);
                Vars.state.rules.sector = switch (region) {
                    case 0 -> Planets.serpulo.sectors.get(170);
                    case 1 -> Planets.erekir.sectors.get(10);
                    default -> null;
                };
                Vars.state.rules.enemyCoreBuildRadius = radius;
                Vars.world.setGenerating(true);
                for (int i = 0; i < 10_000; i++) {
                    int x = i % 100, y = i / 100;
                    Vars.world.tiles.set(x, y, new Tile(x, y, floors[(i+y)%5], i == 100 ? 1 : i%7 == 0 ? 167 : 0, 0));
                }
                Vars.world.setGenerating(false);
                arc.Events.fire(new mindustry.game.EventType.WorldLoadEvent());
                if (other != 0) Vars.world.tile(other).setBlock(surviving, Team.crux, 0);
                if (Team.crux.cores().size != (other == 0 ? 0 : 1))
                    throw new AssertionError("missing core at " + other);
                CheckPathfinder.pack();
                var center = Vars.world.tile(origin);
                Team.crux.data().timeDestroy(center.worldx() + destroyed.offset,
                    center.worldy() + destroyed.offset, radius);
                for (int i = 0; i < 10_000; i++) {
                    int x = i % 100, y = i / 100;
                    var tile = Vars.world.tile(x, y);
                    int floor = in.readShort(), overlay = in.readShort();
                    if (floor != tile.floorID() || overlay != tile.overlayID()) {
                        if (++different <= 5) System.err.println("case=" + cases + " block=" + destroyed +
                            " radius=" + radius + " at " + x + "," + y + " Rust=" + floor + "/" + overlay +
                            " Java=" + tile.floorID() + "/" + tile.overlayID());
                    }
                    if (tile.floorID() != floors[(i+y)%5]) changed++;
                    if (tile.overlayID() == Blocks.oreCopper.id) ore++;
                }
                cases++;
            }
        }
        edited(path);
        if (cases != 162 || different != 0 || changed != 16_404 || ore != 231_498)
            throw new AssertionError("capture terrain cases=" + cases + " diff=" + different +
                " changed=" + changed + " ore=" + ore);
        System.out.println("OK local capture terrain cases=" + cases + " cells=" + cases * 10_000 +
            " changed=" + changed + " ore=" + ore + " edited=8 reloads=8");
    }
}
