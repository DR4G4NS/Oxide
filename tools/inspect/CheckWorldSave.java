import arc.Core;
import arc.mock.MockApplication;
import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.zip.InflaterInputStream;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.io.SaveIO;
import mindustry.net.Net;
import mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild;
import mindustry.world.blocks.units.UnitAssembler;
import mindustry.world.blocks.units.UnitAssembler.UnitAssemblerBuild;
import mindustry.world.blocks.units.UnitAssemblerModule.UnitAssemblerModuleBuild;

/** Decode complete Oxide saves with the official save loader and continue live buildings. */
public final class CheckWorldSave {
    static void load(Path path) throws IOException {
        try (var in = new InflaterInputStream(Files.newInputStream(path))) {
            SaveIO.load(in, Vars.world.context);
        }
    }

    static void checkBannedFactory(Path dir) throws IOException {
        load(dir.resolve("factory-banned.msav"));
        var build = (UnitFactoryBuild)Vars.world.build(44, 104);
        if (!UnitTypes.dagger.isBanned() || build.block != Blocks.groundFactory
            || build.currentPlan != -1 || build.progress != 0f || build.payload != null)
            throw new AssertionError("factory ban missing in full MSAV");
        build.currentPlan = 0;
        build.updateTile();
        if (build.currentPlan != -1) throw new AssertionError("banned plan active");
        var in = new DataInputStream(new ByteArrayInputStream(Files.readAllBytes(dir.resolve("factory-banned.bin"))));
        build.readSync(Reads.get(in), build.version());
        if (in.available() != 0 || build.currentPlan != -1 || build.efficiency != 0f)
            throw new AssertionError("banned plan on the wire");
        Vars.state.rules.bannedUnits.clear();
        for (int tick = 360; tick < 600; tick++) {
            build.updateConsumption();
            build.updateTile();
        }
        if (build.currentPlan != -1 || build.progress != 0f || build.payload != null
            || build.items.get(Items.lead) != 10 || build.items.get(Items.silicon) != 10)
            throw new AssertionError("unexpected factory restart after rule change");
        System.out.println("OK full MSAV factory deselection ticks=600");
    }

    static void checkAssemblers(Path dir) throws IOException {
        for (int block = 393; block <= 395; block++) {
            for (int tier = 0; tier < 2; tier++) {
                load(dir.resolve("assembler-" + block + "-" + tier + ".msav"));
                var assembler = (UnitAssemblerBuild)Vars.world.build(20, 20);
                var plan = ((UnitAssembler)Vars.content.block(block)).plans.get(tier);
                var unit = plan.requirements.get(0).item;
                var wall = plan.requirements.get(1).item;
                if (assembler.block.id != block || assembler.progress != 0.375f
                    || assembler.getPayloads().get(unit) != 2 || assembler.getPayloads().get(wall) != 3
                    || assembler.commandPos == null || !assembler.commandPos.equals(new arc.math.geom.Vec2(210f, 75f))
                    || assembler.liquids.get(Liquids.cyanogen) != 37f
                    || !assembler.payVector.equals(new arc.math.geom.Vec2(-13f, 2f)) || assembler.payRotation != 95f
                    || assembler.payload == null || assembler.payload.content() != (tier == 0 ? unit : wall))
                    throw new AssertionError("assembler state " + block + " tier " + tier);
                if (tier == 1) {
                    var module = (UnitAssemblerModuleBuild)Vars.world.build(38, 20);
                    if (module.payload == null || module.payload.content() != unit
                        || !module.payVector.equals(new arc.math.geom.Vec2(4f, -1f)) || module.payRotation != 183f)
                        throw new AssertionError("module state " + block);
                }
                var drone = Groups.unit.getByID(803);
                if (!(drone instanceof BuildingTetherPayloadUnit tether) || tether.building() != assembler)
                    throw new AssertionError("assembler tether " + drone);
            }
        }
        System.out.println("OK full MSAV assembler tiers=6 payloads, progress, rally and drones");
    }

    public static void main(String[] args) throws Exception {
        Vars.headless = true;
        Core.app = new MockApplication();
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new GameState();
        Vars.content.init();
        Vars.world = new World();
        Vars.net = new Net(null);
        Vars.customMapDirectory = new arc.files.Fi(args[0]);
        Vars.maps = new mindustry.maps.Maps();
        Vars.waves = new Waves();
        Vars.player = Player.create();
        Groups.init();
        Vars.indexer = new BlockIndexer();
        Vars.spawner = new WaveSpawner();
        Vars.controlPath = new ControlPathfinder();
        Vars.pathfinder = new Pathfinder();
        Vars.logic = new Logic();
        Time.delta = 1f;
        checkBannedFactory(Path.of(args[0]));
        checkAssemblers(Path.of(args[0]));
    }
}
