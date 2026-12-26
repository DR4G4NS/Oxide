import arc.Core;
import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.Groups;
import mindustry.net.Net;
import mindustry.world.blocks.distribution.Conveyor;
import mindustry.world.blocks.distribution.Conveyor.ConveyorBuild;

/** Read Oxide's requested BlockSnapshot while running each client's belt prediction. */
public final class CheckArmoredConveyor {
    static void near(float actual, float expected, String label) {
        if (!(Math.abs(actual - expected) < 0.00001f))
            throw new AssertionError(label + " got=" + actual + " expected=" + expected);
    }

    static void readSnapshot(Path file, ConveyorBuild belt) throws IOException {
        var in = new DataInputStream(new ByteArrayInputStream(Files.readAllBytes(file)));
        if (in.readShort() != 1 || in.readShort() != in.available()
            || in.readInt() != belt.pos() || in.readShort() != belt.block.id)
            throw new AssertionError("BlockSnapshot envelope " + file);
        belt.readSync(Reads.get(in), belt.version());
        if (in.available() != 0 || belt.len != 1 || belt.ids[0] != Items.copper
            || belt.items.total() != 1 || belt.items.get(Items.copper) != 1)
            throw new AssertionError("unread bytes or wrong belt inventory " + file);
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        Vars.state = new GameState();
        Vars.net = new Net(null);
        Groups.init();
        Vars.world = new World();
        Vars.world.resize(40, 40).fill();
        Vars.indexer = new BlockIndexer();
        Time.delta = 1f;
        var type = (Conveyor)Blocks.armoredConveyor;
        near(type.speed, Version.buildString().equals("160.5") ? 0.08f : 0.0801f, "speed");
        var tile = Vars.world.tile(10, 10);
        tile.setBlock(type, Team.sharded, 0);
        var belt = (ConveyorBuild)tile.build;
        belt.efficiency = 1f;
        for (int tick = 1; tick <= 480; tick++) {
            if (tick == 353) belt.handleStack(Items.copper, 1, null);
            belt.updateTile();
            if (tick == 360) {
                near(belt.ys[0], 8f * type.speed, "local prediction");
                readSnapshot(Path.of(args[0], "armored-" + Version.buildString() + "-360.bin"), belt);
                // ConveyorBuild.read performs one local update after reading
                // the authoritative offset, which is quantized to one byte.
                near(belt.ys[0], 163f / 255f + type.speed, "corrected offset");
            }
        }
        near(belt.ys[0], 1f, "backpressure before read");
        readSnapshot(Path.of(args[0], "armored-" + Version.buildString() + "-480.bin"), belt);
        near(belt.ys[0], 1f, "backpressure after read");
        System.out.println("OK armored conveyor client=" + Version.buildString() + " ticks=480 speed=" + type.speed);
    }
}
