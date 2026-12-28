import arc.struct.Queue;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.entities.units.BuildPlan;
import mindustry.gen.*;
import mindustry.io.TypeIO;
import mindustry.world.blocks.defense.BuildTurret.BuildTurretBuild;

/** Compare the generated snapshot reader, BuilderComp and the block's proxy unit. */
public final class CheckPlanDirections {
    private static byte[] serialize(Queue<BuildPlan> plans) {
        var bytes = new ByteArrayOutputStream();
        var writer = Writes.get(new DataOutputStream(bytes));
        for (BuildPlan plan : plans) TypeIO.writePlan(writer, plan);
        return bytes.toByteArray();
    }

    private static void check(String context, byte[] rust, byte[] actual) {
        int offset = Arrays.mismatch(rust, actual);
        if (offset != -1) throw new AssertionError(context + " byte=" + offset
            + " Rust size=" + rust.length + " JAR size=" + actual.length);
    }

    static void placement(DataInputStream in) throws Exception {
        Vars.fogControl = new mindustry.game.FogControl();
        Vars.state.rules.enemyCoreBuildRadius = 0f;
        Vars.state.rules.infiniteResources = true;
        Vars.state.rules.instantBuild = true;
        Vars.state.rules.editor = true;
        Vars.state.rules.derelictRepair = true;
        Vars.state.stats = new mindustry.game.GameStats();
        var team = mindustry.game.Team.sharded;
        var builder = mindustry.content.UnitTypes.alpha.create(team);
        builder.id = 2_500_007;
        var queue = Groups.unit.getByID(3_000_012).plans;
        for (int i = 0; i < 256; i++) {
            var p = queue.get(queue.size - 512 + i);
            var tile = Vars.world.tile(p.x, p.y);
            for (int attempt = 0; attempt < 3; attempt++) {
                var buf = new ByteArrayOutputStream();
                if (mindustry.world.Build.validPlace(p.block, team, p.x, p.y, p.rotation)) {
                    var call = new BeginPlaceCallPacket();
                    call.unit = builder;
                    call.team = team;
                    call.result = p.block;
                    call.x = p.x;
                    call.y = p.y;
                    call.rotation = p.rotation;
                    buf.write(13);
                    call.write(Writes.get(new DataOutputStream(buf)));
                    mindustry.world.Build.beginPlace(builder, p.block, team, p.x, p.y, p.rotation, null);
                }
                int direction = in.readUnsignedByte();
                if (tile.build == null || tile.team() != team || (tile.build.rotation & 255) != direction)
                    throw new AssertionError("tile direction " + i + " attempt=" + attempt);
                check("begin " + i + " attempt=" + attempt, in.readNBytes(in.readUnsignedShort()), buf.toByteArray());
                if (attempt == 0) {
                    mindustry.world.blocks.ConstructBlock.constructFinish(
                        tile, p.block, builder, (byte)tile.build.rotation, team, null);
                }
                int built = in.readInt();
                if (Vars.state.stats.buildingsBuilt != built || Vars.state.stats.getPlaced(p.block) != built)
                    throw new AssertionError("rotation and reclaim counts at " + i + " attempt=" + attempt
                        + " Rust=" + built + " JAR=" + Vars.state.stats.buildingsBuilt);
                if (attempt == 1) tile.setBlock(p.block, mindustry.game.Team.derelict, 0);
            }
        }
    }

    public static void main(String[] args) throws Exception {
        var dir = Path.of(args[0]);
        Version.init();
        CheckWorldSave.setup(dir);
        CheckWorldSave.load(dir.resolve("directions.msav"));
        String stem = "directions-" + Version.buildString();
        var expected = new ByteArrayOutputStream();
        int batches, plans = 0;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve(stem + ".bin"))))) {
            batches = in.readInt();
            for (int i = 0; i < batches; i++) {
                int n = in.readInt();
                if (n <= 0 || n > 20) throw new AssertionError("snapshot length " + n);
                // Each record in this trace is a place with an explicit null config.
                var body = new ByteArrayOutputStream();
                var out = new DataOutputStream(body);
                out.write(new byte[55]);
                out.writeInt(n);
                out.write(in.readNBytes(10*n));
                out.write(new byte[16]);
                var packet = new ClientSnapshotCallPacket();
                packet.read(Reads.get(new DataInputStream(new ByteArrayInputStream(body.toByteArray()))), body.size());
                packet.handled();
                if (packet.plans.size != n || in.readInt() != n) throw new AssertionError("queue length");
                var records = in.readNBytes(10*n);
                check("snapshot " + i, records, serialize(packet.plans));
                expected.write(records);
                plans += n;
            }
            placement(in);
            if (in.read() != -1) throw new AssertionError("trailing directions");
        }
        for (int pass = 0; pass < 2; pass++) {
            if (pass != 0) CheckWorldSave.load(dir.resolve(stem + ".msav"));
            var builder = Groups.unit.getByID(3_000_012);
            var tower = (BuildTurretBuild)Vars.world.tile(64, 64).build;
            check("unit pass " + pass, expected.toByteArray(), serialize(builder.plans));
            check("tower pass " + pass, expected.toByteArray(), serialize(tower.unit().plans()));
        }
        System.out.println("OK plan directions build=" + Version.buildString() + " snapshots=" + batches
            + " plans=" + plans + " units=2 towers=2 placements=768");
    }
}
