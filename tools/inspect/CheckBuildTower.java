import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.entities.units.BuildPlan;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.Build;
import mindustry.world.Tile;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;
import mindustry.world.blocks.defense.BuildTurret.BuildTurretBuild;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Compare a tower's own queue, material debits and real construction sites on the same clock. */
public final class CheckBuildTower {
    static int errors, mode, tick, ticks, finished, active, packets;
    static final Set<String> seen = new HashSet<>();
    static final int[][] targets = {{44, 56}, {82, 73}, {62, 45}, {70, 94}};
    static void fail(String field, String detail) {
        if (seen.add(mode + "/" + field) && seen.size() <= 50)
            System.err.println("tower " + mode + " tick=" + tick + " " + field + " " + detail);
        errors++;
    }
    static void check(String key, float jar, float rust) {
        if (jar != rust)
            fail(key, "jar=" + jar + " oxide=" + rust);
    }
    static void compare(String name, byte[] jar, byte[] rust) {
        int i = Arrays.mismatch(jar, rust);
        if (i >= 0)
            fail(name,
                "first=" + i + " jar=" + HexFormat.of().formatHex(jar)
                    + " oxide=" + HexFormat.of().formatHex(rust));
    }
    static byte[] data(DataInputStream input) throws IOException {
        byte[] bytes = new byte[input.readUnsignedShort()];
        input.readFully(bytes);
        return bytes;
    }

    static byte[] frame(BuildTurretBuild tower, Tile tile, boolean begin) throws IOException {
        var buf = new ByteArrayOutputStream();
        var out = new Writes(new DataOutputStream(buf));
        if (begin) {
            var p = new BeginPlaceCallPacket();
            p.team = tower.team;
            p.unit = tower.unit();
            p.result = Blocks.copperWallLarge;
            p.x = tile.x;
            p.y = tile.y;
            out.b(13);
            p.write(out);
        } else {
            var p = new ConstructFinishCallPacket();
            p.builder = tower.unit();
            p.team = tower.team;
            p.tile = tile;
            p.block = Blocks.copperWallLarge;
            out.b(35);
            p.write(out);
        }
        return buf.toByteArray();
    }
    static void run(DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Time.time = 0;
        Time.delta = 1;
        Vars.state = new GameState();
        var r = Vars.state.rules;
        r.waves = false;
        r.attackMode = true;
        r.enemyCoreBuildRadius = 0;
        r.unitCap = 1000;
        r.buildSpeedMultiplier = mode == 7 ? 0.65f : 1f;
        r.infiniteResources = mode == 9;
        Vars.indexer = new BlockIndexer();
        for (int y = 0; y < 144; y++)
            for (int x = 0; x < 144; x++) Vars.world.tiles.set(x, y, new Tile(x, y, 33, 0, 0));
        var team = Team.crux;
        team.rules().cheat = mode == 8;
        var start = Vars.world.tile(20, 20);
        start.setBlock(Blocks.coreShard, team, 0);
        var core = (CoreBuild) start.build;
        Vars.indexer.addIndex(start);
        Vars.state.teams.registerCore(core);
        core.items.set(Items.copper, in.readInt());
        var place = Vars.world.tile(64, 64);
        place.setBlock(Blocks.buildTower, team, 0);
        var b = (BuildTurretBuild) place.build;
        var scale = Building.class.getDeclaredField("timeScale");
        scale.setAccessible(true);
        scale.setFloat(b, in.readFloat());
        var goals = new Tile[targets.length];
        var old = new int[targets.length];
        for (int k = 0; k < targets.length; k++) {
            var t = goals[k] = Vars.world.tile(targets[k][0], targets[k][1]);
            // Building destruction prepends the newest team blueprint.
            team.data().plans.addFirst(
                new Teams.BlockPlan(t.x, t.y, (short) 0, Blocks.copperWallLarge, null));
        }
        Unit leader = null;
        if (mode >= 12) {
            team.data().plans.clear();
            leader = UnitTypes.poly.create(team);
            leader.set(mode == 14 ? 125f : 480f, 445f);
            leader.add();
            team.data().tree().insert(leader);
            var g = goals[0];
            leader.addBuild(new BuildPlan(g.x, g.y, 0, Blocks.copperWallLarge));
            Build.beginPlace(leader, Blocks.copperWallLarge, team, g.x, g.y, 0, null);
            old[0] = g.blockID();
        }
        var buf = new ByteArrayOutputStream();
        var out = new Writes(new DataOutputStream(buf));
        for (tick = 1; tick <= 480; tick++) {
            Time.delta = in.readFloat();
            Time.time += Time.delta;
            Vars.state.tick += Time.delta;
            if (leader != null) {
                leader.updateBuilding(!(mode == 13 && tick >= 23 && tick < 85));
                if (mode == 14 && tick == 95) {
                    team.data().tree().remove(leader);
                    leader.set(480f, 445f);
                    team.data().tree().insert(leader);
                }
                if (mode == 15 && tick == 28)
                    leader.plans().clear();
            }
            b.power.status = in.readFloat();
            b.enabled = in.readBoolean();
            float refill = in.readFloat();
            if (refill >= 0)
                b.liquids.set(Liquids.nitrogen, refill);
            if (mode == 3 && tick == 127)
                core.items.set(Items.copper, 500);
            boolean draw = in.readBoolean();
            if (draw != (b.shouldConsumePower && b.shouldConsume()))
                fail("power", "jar=" + (b.shouldConsumePower && b.shouldConsume()) + " oxide=" + draw);
            b.updateConsumption();
            b.updateTile();
            check("efficiency", b.efficiency, in.readFloat());
            if (b.efficiency > 0)
                active++;
            check("nitrogen", b.liquids.get(Liquids.nitrogen), in.readFloat());
            check("copper", core.items.get(Items.copper), in.readInt());
            var frames = new ArrayList<byte[]>();
            for (int k = 0; k < goals.length; k++) {
                var t = goals[k];
                int block = t.blockID();
                check("block-" + k, block, in.readShort());
                check("progress-" + k, t.build instanceof ConstructBuild construct ? construct.progress : 0,
                    in.readFloat());
                if (block != old[k]) {
                    if (old[k] == 0)
                        frames.add(frame(b, t, true));
                    if (t.block() == Blocks.copperWallLarge) {
                        frames.add(frame(b, t, false));
                        finished++;
                    }
                    old[k] = block;
                }
            }
            buf.reset();
            b.write(out);
            compare("plans", buf.toByteArray(), data(in));
            if (tick % 60 == 0) {
                buf.reset();
                b.writeAll(out);
                compare("sync", buf.toByteArray(), data(in));
            }
            int count = in.readUnsignedByte();
            check("events", frames.size(), count);
            for (int i = 0; i < count; i++) {
                byte[] rust = data(in);
                if (i < frames.size())
                    compare("packet", frames.get(i), rust);
            }
            packets += frames.size();
            ticks++;
        }
    }
    public static void main(String[] args) throws Exception {
        CheckBuilderOrders.setup();
        try (var in = new DataInputStream(
                 new BufferedInputStream(Files.newInputStream(Path.of(args[0], "build-towers.bin"))))) {
            for (mode = 0; mode < 16; mode++) run(in);
            if (in.read() != -1)
                throw new IOException("trailing data");
        }
        if (errors != 0 || finished != 39 || packets != 75 || active != 2069)
            throw new AssertionError(
                "errors=" + errors + " finished=" + finished + " packets=" + packets + " active=" + active);
        System.out.println("OK build towers build=" + Version.buildString() + " cases=" + mode
            + " ticks=" + ticks + " finished=" + finished + " packets=" + packets + " active=" + active);
    }
}
