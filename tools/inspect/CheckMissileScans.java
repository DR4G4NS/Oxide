import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;

/** Observe the actual target held by MissileAI, including the turns
 * between searches. Rebuilding both belts invalidates the old object. */
final class CheckMissileScans {
    static void run(String folder) throws Exception {
        var lock = AIController.class.getDeclaredField("target");
        lock.setAccessible(true);
        var next = mindustry.entities.EntityGroup.class.getDeclaredField("lastId");
        next.setAccessible(true);
        var errors = new TreeMap<String, Integer>();
        int steps = 0, locks = 0, turns = 0;
        var path = Path.of(folder, "mscan-" + Version.buildString() + ".bin");
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))) {
            for (int n = 0; n < 189; n++) {
                int bullet = in.readShort(), mode = in.readUnsignedByte(), id = in.readInt();
                int edit = in.readUnsignedByte();
                float start = in.readFloat();
                Groups.clear();
                Vars.state = new GameState();
                Vars.indexer = new BlockIndexer();
                var owner = Vars.content.unit(45).create(Team.sharded);
                owner.set(64, 64);
                Time.clear();
                Time.setInternalTime(start);
                Time.time = start;
                Time.delta = 1;
                next.setInt(null, id);
                Vars.content.bullet(bullet).create(owner, Team.sharded, 128, 128, 0);
                Unit missile = Groups.unit.getByID(id);
                missile.apply(mindustry.content.StatusEffects.disarmed, 100);
                int previous = -1;
                var west = Vars.world.tile(15, 16);
                var east = Vars.world.tile(17, 16);
                for (int step = 1; step <= 32; step++) {
                    if (step == 1 || edit == 1 && (step == 2 || step == 11 || step == 21)) {
                        for (var tile : List.of(west, east)) {
                            var old = tile.build;
                            tile.setAir();
                            tile.setBlock(Vars.content.block(257), Team.crux, 0);
                            Vars.indexer.addIndex(tile);
                            if (old == tile.build) throw new AssertionError("same belt");
                        }
                    }
                    if (edit == 2) {
                        Team team = switch (step) {
                            case 2, 11, 21 -> Team.sharded;
                            case 3, 12, 22 -> Team.crux;
                            default -> null;
                        };
                        if (team != null) {
                            west.build.changeTeam(team);
                            east.build.changeTeam(team);
                        }
                    }
                    Time.delta = in.readFloat();
                    owner.aimX = in.readFloat();
                    owner.aimY = 128;
                    missile.set(128, 128);
                    missile.vel.setZero();
                    missile.updateLastPosition();
                    if (mode == 8 && step == 12) {
                        Time.setInternalTime(0);
                        Time.time = 0;
                    }
                    Time.update();
                    float expected = in.readFloat();
                    if (Time.time != expected) throw new AssertionError("simulation clock " + expected + "/" + Time.time);
                    Vars.state.teams.updateTeamStats();
                    Groups.unit.updatePhysics();
                    missile.update();
                    var actual = lock.get(missile.controller());
                    if (missile.dead || actual != null && actual != west.build && actual != east.build)
                        throw new AssertionError("carrier=" + bullet + " step=" + step + " stale target=" + actual);
                    int pos = actual == null ? -1 : ((Building)actual).pos();
                    int rust = in.readInt();
                    if (pos != rust) {
                        String key = mode + "/" + edit;
                        if (errors.merge(key, 1, Integer::sum) == 1)
                            System.err.println("scan " + key + " step=" + step + " carrier=" + bullet + " Rust=" + rust + " JAR=" + pos);
                    }
                    steps++;
                    if (pos != -1) locks++;
                    if (pos != previous) turns++;
                    previous = pos;
                }
                west.setAir();
                east.setAir();
            }
            if (in.read() != -1) throw new AssertionError("extra missile scan data");
        }
        Groups.clear();
        String summary = " ticks=" + steps + " locks=" + locks + " turns=" + turns;
        if (!errors.isEmpty() || steps != 6048 || locks != 4354 || turns != 1274)
            throw new AssertionError(summary + " " + errors);
        System.out.println("OK missile scans" + summary);
    }
}
