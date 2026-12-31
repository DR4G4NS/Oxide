import arc.math.Angles;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.UnitTypes;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Run the official homing update with a turn large enough to expose
 * its chosen point. The initial bearing cannot point at any candidate. */
public final class CheckHoming {
    static final Map<String,Integer> errors = new TreeMap<>();
    static int differences, locked, checks;
    static void scene(DataInputStream in, int layout) throws IOException {
        Groups.clear();
        Vars.state = new GameState();
        Vars.state.rules.unitCap = 1000;
        Vars.state.rules.pvp = true;
        Vars.world = new World();
        Vars.world.resize(40, 40).fill();
        Vars.world.beginMapLoad();
        Vars.indexer = new BlockIndexer();
        Vars.fogControl = new FogControl();
        Vars.fogControl.resetFog();
        for (int i = in.readUnsignedByte(); i > 0; i--) {
            Tile tile = Vars.world.tile(in.readInt());
            tile.setBlock(Vars.content.block(in.readShort()), Team.get(in.readUnsignedByte()), 0);
            tile.build.health = in.readFloat();
            Vars.indexer.addIndex(tile);
        }
        Unit first = null;
        for (int i = in.readUnsignedByte(); i > 0; i--) {
            Team team = Team.get(in.readUnsignedByte());
            Unit u = Vars.content.unit(in.readShort()).create(team);
            u.set(in.readFloat(), in.readFloat());
            u.add();
            u.elevation = in.readFloat();
            if (first == null) first = u;
        }
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();

        var t = UnitTypes.gamma.weapons.first().bullet;
        t.homingPower = 9f;
        t.homingDelay = -1f;
        var b = Bullet.create();
        b.set(61f, 35f);
        b.team = Team.sharded;
        b.type = t;
        var rules = Vars.state.rules;
        for (int i = 0; i < 2880; i++) {
            int mode = in.readUnsignedByte();
            rules.fog = mode == 1 || mode == 2;
            rules.staticFog = mode == 1;
            rules.coreCapture = mode == 3;
            rules.limitMapArea = mode == 4;
            rules.limitX = 19;
            rules.limitY = 7;
            rules.limitWidth = 18;
            rules.limitHeight = 30;
            b.aimX = in.readFloat();
            b.aimY = in.readFloat();
            b.aimTile = b.aimX < 0 ? null : Vars.world.tileWorld(b.aimX, b.aimY);
            t.homingRange = in.readFloat();
            int mask = in.readUnsignedByte();
            t.healPercent = (mask & 1) == 1 ? 2 : 0;
            t.collidesAir = mask % 6 < 4;
            t.collidesGround = mask % 6 / 2 != 1;
            b.collided.clear();
            if (mask >= 6) {
                b.collided.add(Vars.world.tile(12, 12).build.id);
                b.collided.add(Vars.world.tile(18, 18).build.id);
                if (first != null) b.collided.add(first.id);
            }
            b.vel.set(-1f, -1f);
            t.updateHoming(b);
            boolean found = in.readBoolean();
            float x = found ? in.readFloat() : 0, y = found ? in.readFloat() : 0;
            float want = found ? b.angleTo(x, y) : 225f;
            float actual = b.rotation();
            if (Angles.angleDist(want, actual) > 0.04f || !Float.isFinite(actual)) {
                differences++;
                String group = layout + "/" + mode;
                if (errors.merge(group, 1, Integer::sum) <= 2) {
                    System.err.printf("layout/mode=%s aim=%.1f,%.1f range=%.1f mask=%d Rust=(%.1f,%.1f) %.4f stock=%.4f%n",
                        group, b.aimX, b.aimY, t.homingRange, mask, x, y, want, actual);
                }
            }
            if (Angles.angleDist(actual, 225f) > 0.04f) locked++;
            checks++;
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Groups.resize(-48,-48,416,416);
        var path = Path.of(args[0], "homing-" + Version.buildString() + ".bin");
        try (var input = new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))) {
            for (int i = 0; i < 8; i++) scene(input, i);
            if (input.read() != -1) throw new AssertionError("trailing homing samples");
        }
        if (differences != 0) throw new AssertionError("homing mismatches=" + differences + " locked=" + locked + " " + errors);
        System.out.printf("OK homing build=%s checks=%d locked=%d%n", Version.buildString(), checks, locked);
    }
}
