import java.io.DataInputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.zip.InflaterInputStream;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.core.NetClient;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.io.SaveIO;

/** Load the manual Rust exports and the two immutable historical controls. */
public final class ProbeManualSaves {
    static void read(Path path, int revision, int width, int height, boolean wall) throws Exception {
        try (var input = new DataInputStream(new InflaterInputStream(Files.newInputStream(path)))) {
            SaveIO.readHeader(input);
            if (input.readInt() != revision)
                throw new AssertionError(path + " save version");
        }
        Vars.logic.reset();
        CheckWorldSave.load(path);
        if (Vars.world.width() != width || Vars.world.height() != height)
            throw new AssertionError(path + " dimensions");
        if (wall) {
            var build = Vars.world.build(10, 10);
            if (build == null || build.block != Blocks.copperWall || build.team != Team.sharded
                    || build.health != build.maxHealth || build.health != 320f)
                throw new AssertionError(path + " damaged or missing wall");
        }
    }

    public static void main(String[] args) throws Exception {
        var output = Path.of(args[0]);
        var frozen = Path.of(args[1]);
        Version.init();
        CheckWorldSave.setup(output);
        Vars.netClient = new NetClient();
        Vars.mods = new mindustry.mod.Mods();
        arc.Core.files = new arc.mock.MockFiles();
        for (int version : new int[]{7, 11})
            read(output.resolve("msav-probe-v" + version + ".msav"), version, 300, 300, true);
        for (int version : new int[]{12, 13})
            read(output.resolve("msav-probe/probe-v" + version + ".msav"), version, 2, 2, false);
        read(frozen.resolve("official-save12-empty.msav"), 12, 2, 2, false);
        read(frozen.resolve("official-save13-empty.msav"), 13, 150, 250, false);
        System.out.println("OK manual saves build=" + Version.buildString() + " exports=4 controls=2 walls=2");
    }
}
