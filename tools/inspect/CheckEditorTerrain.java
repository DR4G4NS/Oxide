import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.UnitTypes;
import mindustry.core.Version;
import mindustry.entities.units.BuildPlan;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.*;

/** Compare editor queue validation, instant placement, emitted TypeIO and native reload. */
public final class CheckEditorTerrain {
    static int errors, accepted, placed;
    static String at;
    static void check(String field, Object rust, Object original) {
        if (!Objects.equals(rust, original) && ++errors <= 20)
            System.err.println(at + " " + field + " Rust=" + rust + " JAR=" + original);
    }

    record Layers(short floor, short ore, short wall, byte ground, byte glyph, int color) {
        static Layers get(Tile t) {
            boolean keep = t.shouldSaveData();
            return new Layers(t.floor().id, t.overlay().id, t.block().id,
                keep ? t.floorData : 0, keep ? t.overlayData : 0, keep ? t.extraData : 0);
        }
        static Layers read(DataInputStream in) throws IOException {
            return new Layers(in.readShort(), in.readShort(), in.readShort(),
                in.readByte(), in.readByte(), in.readInt());
        }
    }

    static byte[] packet(Unit actor, BuildPlan plan) {
        var call = new BeginPlaceCallPacket();
        call.unit = actor;
        call.team = actor.team;
        call.result = plan.block;
        call.x = plan.x;
        call.y = plan.y;
        call.rotation = plan.rotation;
        call.placeConfig = plan.config;
        var buf = new ByteArrayOutputStream();
        buf.write(13);
        call.write(Writes.get(new DataOutputStream(buf)));
        return buf.toByteArray();
    }

    static void load(Path dir, String file) throws Exception {
        CheckWorldSave.load(dir.resolve(file));
        CheckCampaign.stopPathfinder();
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        var dir = Path.of(args[0]);
        CheckWorldSave.setup(dir);
        Vars.collisions = new mindustry.entities.EntityCollisions();
        Vars.fogControl = new FogControl();
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        load(dir, "terrain-start.msav");
        var team = Team.sharded;
        var alpha = UnitTypes.alpha.create(team);
        alpha.id = 2_500_007;
        alpha.updateBuilding = true;
        var r = Vars.state.rules;
        r.waves = false;
        r.enemyCoreBuildRadius = 0f;
        r.infiniteResources = true;
        r.instantBuild = true;
        var cells = new TreeMap<Integer, Layers>();
        var tested = new HashSet<Block>();
        int steps, markers;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("terrain.bin"))))) {
            steps = in.readInt();
            for (int i = 0; i < steps; i++) {
                r.editor = in.readBoolean();
                var t = Vars.world.tile(in.readInt());
                var block = Vars.content.block(in.readShort());
                int rotation = in.readUnsignedByte();
                Integer config = in.readBoolean() ? Integer.valueOf(in.readInt()) : null;
                tested.add(block);
                at = "step " + i + " " + t.x + "," + t.y + " " + t.block().name + " -> " + block.name;
                var plan = new BuildPlan(t.x, t.y, rotation, block, config);
                plan.rotation = rotation;
                alpha.plans.addLast(plan);
                alpha.validatePlans();
                boolean ok = Build.validPlace(block, team, t.x, t.y, rotation);
                check("valid", in.readBoolean(), ok);
                if (ok) accepted++;
                boolean sent = ok && !alpha.plans.isEmpty();
                var wire = in.readNBytes(in.readUnsignedShort());
                var expected = sent ? packet(alpha, plan) : new byte[0];
                check("BeginPlace", Arrays.toString(wire), Arrays.toString(expected));
                if (sent) placed++;
                alpha.updateBuildLogic();
                check("pending", 0, alpha.plans.size);
                alpha.plans.clear();
                check("live", Layers.read(in), Layers.get(t));
                cells.put(t.pos(), Layers.get(t));
            }
            at = "live spawn order";
            markers = in.readInt();
            check("count", markers, Vars.spawner.countSpawns());
            for (int i = 0; i < markers; i++) {
                int pos = in.readInt();
                if (i < Vars.spawner.countSpawns()) check("spawn " + i, pos, Vars.spawner.getSpawns().get(i).pos());
            }
            if (in.read() != -1) throw new AssertionError("trailing terrain");
        }
        for (var block : Vars.content.blocks()) {
            if (block.id != 0 && block.instantBuild != tested.contains(block))
                throw new AssertionError("instant block inventory " + block);
        }
        var actual = Vars.state.stats;
        load(dir, "terrain-final.msav");
        at = "MSAV after editor placement";
        check("completed", Vars.state.stats.buildingsBuilt, actual.buildingsBuilt);
        for (var block : Vars.content.blocks())
            check("count " + block.name, Vars.state.stats.getPlaced(block), actual.getPlaced(block));
        for (var entry : cells.entrySet()) {
            at = "MSAV " + entry.getKey();
            check("restored", Layers.get(Vars.world.tile(entry.getKey())), entry.getValue());
        }
        if (errors != 0) throw new AssertionError(errors + " terrain differences, valid=" + accepted + ", placed=" + placed);
        System.out.println("OK editor terrain build=" + Version.buildString() + " blocks=" + tested.size()
            + " steps=" + steps + " valid=" + accepted + " placed=" + placed
            + " restored=" + cells.size() + " markers=" + markers);
    }
}
