import java.io.ByteArrayInputStream;
import java.io.DataInputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import arc.Core;
import arc.util.io.Reads;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Blocks;
import mindustry.content.UnitTypes;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.core.World;
import mindustry.game.Team;
import mindustry.gen.Groups;
import mindustry.net.Net;
import mindustry.world.blocks.units.Reconstructor.ReconstructorBuild;

/** Read complete Rust-produced snapshots using the external target client. */
public final class CheckReconstructorSnapshots {
    public static void main(String[] args) throws Exception {
        Vars.headless = true;
        Core.app = new arc.mock.MockApplication();
        Core.audio = new arc.mock.MockAudio();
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
        Vars.world.tile(10, 10).setBlock(Blocks.additiveReconstructor, Team.sharded, 0);
        ReconstructorBuild build = (ReconstructorBuild)Vars.world.tile(10, 10).build;
        Path directory = Path.of(args[0]);
        read(build, directory.resolve("reconstructor-running.bin"));
        if (!build.enabled || build.efficiency != 1f || build.payload == null
                || build.payload.unit.type != UnitTypes.dagger
                || build.progress <= 390f || build.progress >= 420f) {
            throw new AssertionError("running snapshot lost construction state");
        }
        float progress = build.progress;
        float health = build.payload.unit.health;
        read(build, directory.resolve("reconstructor-paused.bin"));
        if (build.enabled || build.efficiency != 0f || build.progress != progress
                || build.payload == null || build.payload.unit.type != UnitTypes.dagger
                || build.payload.unit.health != health) {
            // Payload.read allocates a new local entity ID; saved type/health
            // and construction progress, not that ID, must survive readSync.
            throw new AssertionError("paused snapshot reset payload or progress");
        }
        read(build, directory.resolve("reconstructor-completed.bin"));
        if (!build.enabled || build.efficiency != 0f || build.progress != 0f
                || build.payload == null || build.payload.unit.type != UnitTypes.mace) {
            throw new AssertionError("completed snapshot lost upgraded unit");
        }
        Vars.world.tile(5, 5).setBlock(Blocks.groundFactory, Team.sharded, 0);
        var factory = (mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild)Vars.world.tile(5, 5).build;
        read(factory, directory.resolve("factory-deselected.bin"));
        if (factory.currentPlan != -1 || factory.progress != 0f || factory.payload != null
                || factory.efficiency != 0f) {
            throw new AssertionError("factory snapshot reselected or restarted production");
        }
        checkSupply(directory);
        System.out.println("OK reconstructor complete snapshots running/paused/completed");
        System.out.println("OK factory deselection survives complete snapshot read");
    }

    private static int errors;
    private static String phase;

    private static void check(String label, float rust, float reference) {
        if (!(Math.abs(rust - reference) < 0.001f) && errors++ < 28) {
            System.err.printf("%s %s Oxide=%.7f JAR=%.7f%n", phase, label, rust, reference);
        }
    }

    private static void compareBuild(ReconstructorBuild rust, ReconstructorBuild actual,
                                     mindustry.type.Liquid liquid) {
        check("stored", rust.liquids.get(liquid), actual.liquids.get(liquid));
        check("progress", rust.progress, actual.progress);
        check("unit", rust.payload.unit.type.id, actual.payload.unit.type.id);
        check("offset", rust.payVector.x, actual.payVector.x);
        check("efficiency", rust.efficiency, (int)(actual.efficiency * 255f) / 255f);
        check("optional", rust.optionalEfficiency, (int)(actual.optionalEfficiency * 255f) / 255f);
        for (var item : Vars.content.items()) check(item.name, rust.items.get(item), actual.items.get(item));
    }

    private static void checkSupply(Path directory) throws Exception {
        Vars.state.rules.unitCostMultiplier = 1.25f;
        Vars.state.rules.unitBuildSpeedMultiplier = 1.5f;
        Vars.world.beginMapLoad();
        Vars.player = mindustry.gen.Player.create();
        Vars.pathfinder = new mindustry.ai.Pathfinder();
        Vars.controlPath = new mindustry.ai.ControlPathfinder();
        try (var in = new DataInputStream(Files.newInputStream(directory.resolve("reconstructor-supply.bin")))) {
            int scenarios = in.readInt();
            for (int scenario = 0; scenario < scenarios; scenario++) {
                var block = Vars.content.block(in.readShort());
                var type = Vars.content.unit(in.readShort());
                var liquid = Vars.content.liquid(in.readShort());
                phase = block.name + " " + type.name;
                check("capacity", in.readFloat(), block.liquidCapacity);
                Vars.world.tile(10,10).setBlock(block, Team.sharded, 0);
                Vars.world.tile(27,10).setBlock(block, Team.sharded, 0);
                var active = (ReconstructorBuild)Vars.world.build(10,10);
                var target = (ReconstructorBuild)Vars.world.build(27,10);
                active.payload = new mindustry.world.blocks.payloads.UnitPayload(type.create(Team.sharded));
                active.payVector.set(-12f, 0f);
                if (!active.hasUpgrade(type)) throw new AssertionError(phase + " unexpected upgrade rejection");
                for (int i = 0; i < 11; i++) {
                    var sample = Vars.content.liquid(i);
                    check(sample.name + " filter", in.readBoolean() ? 1 : 0, active.acceptLiquid(active, sample) ? 1 : 0);
                }
                for (var item : Vars.content.items()) {
                    int count = 0;
                    while (active.acceptItem(active, item)) {
                        active.handleItem(active, item);
                        if (++count > 3000) throw new AssertionError("unbounded inventory");
                    }
                    check(item.name + " accepted", in.readInt(), count);
                }
                for (int tick = 1; tick <= 480; tick++) {
                    phase = block.name + " " + type.name + " tick=" + tick;
                    arc.util.Time.delta = 1f;
                    arc.util.Time.time += 1f;
                    float amount = in.readFloat();
                    float delivered = Math.min(amount, block.liquidCapacity - active.liquids.get(liquid));
                    check("delivered", in.readFloat(), delivered);
                    active.handleLiquid(active, liquid, delivered);
                    active.power.status = in.readFloat();
                    active.updateConsumption();
                    active.updateTile();
                    check("progress", in.readFloat(), active.progress);
                    check("remaining", in.readFloat(), active.liquids.get(liquid));
                    check("offset", in.readFloat(), active.payVector.x);
                    if (tick == 12 || tick == 160 || tick == 360 || tick == 480) {
                        var bytes = in.readNBytes(in.readInt());
                        var data = new DataInputStream(new ByteArrayInputStream(bytes));
                        target.readSync(Reads.get(data), target.version());
                        if (data.read() != -1) throw new AssertionError(phase + " trailing snapshot");
                        compareBuild(target, active, liquid);
                        if (tick == 360) {
                            data = new DataInputStream(new ByteArrayInputStream(bytes));
                            active.readSync(Reads.get(data), active.version());
                            if (data.read() != -1) throw new AssertionError("trailing resync");
                        }
                    }
                }
                phase = block.name + " " + type.name + " Save13";
                var data = new DataInputStream(new ByteArrayInputStream(in.readNBytes(in.readInt())));
                int revision = data.readUnsignedByte();
                if (revision != target.version()) throw new AssertionError(phase + " revision " + revision);
                target.readAll(Reads.get(data), (byte)revision);
                if (data.read() != -1) throw new AssertionError(phase + " trailing save");
                compareBuild(target, active, liquid);
                System.out.printf("%s progress=%.6f errors=%d%n", phase, active.progress, errors);
            }
            if (in.read() != -1 || errors != 0 || scenarios != 8)
                throw new AssertionError("reconstructor supply mismatches=" + errors);
        }
        System.out.println("OK Reconstructor supply 8 upgrades, 480 ticks, 32 snapshots, 8 saves");
    }

    private static void read(mindustry.gen.Building build, Path path) throws Exception {
        byte[] bytes = Files.readAllBytes(path);
        DataInputStream input = new DataInputStream(new ByteArrayInputStream(bytes));
        build.readSync(Reads.get(input), build.version());
        if (input.available() != 0) throw new AssertionError(path + " trailing bytes=" + input.available());
    }
}
