import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;

/** Drive allied shots through the real core footprint and compare the
 * surviving projectile and both cores at every end-of-frame boundary. */
public final class CheckCoreHealing {
    static int pairs(Path file) throws IOException {
        int passed = 0;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))) {
            for (int i=0; i<5; i++) {
                Groups.clear();
                Time.clear();
                Vars.state = new GameState();
                Vars.state.set(GameState.State.playing);
                Vars.state.rules.coreCapture = true;
                Vars.spawner = new mindustry.ai.WaveSpawner();
                Vars.world = new World();
                Vars.world.resize(40, 40).fill();
                Vars.indexer = new BlockIndexer();
                var site = Vars.world.tile(20,20);
                var block = Vars.content.block(in.readShort());
                var team = Team.get(in.readUnsignedByte());
                var type = Vars.content.bullet(in.readShort());
                site.setBlock(block, team, 0);
                Vars.indexer.addIndex(site);
                site.build.health = in.readFloat();
                site.build.applyHealSuppression(1000, mindustry.graphics.Pal.sapBullet);
                Vars.state.teams.updateTeamStats();
                var first = type.create(null,Team.sharded,160,160,0,30,1,1,null);
                var next = type.create(null,Team.sharded,160,160,0,30,1,1,null);
                Time.update();
                Groups.bullet.updatePhysics();
                Groups.bullet.update();
                Groups.bullet.collide();
                boolean flying = in.readBoolean();
                int side = in.readShort();
                float hp = in.readFloat();
                if (first.isAdded() || next.isAdded() != flying || side != (site.build == null ? -1 : site.team().id)
                        || hp != (site.build == null ? 0f : site.build.health)) {
                    throw new AssertionError(block+" pair="+i+" shot="+type.id+" Rust="+flying+"/"+side+"/"+hp
                        +" JAR="+first.isAdded()+"/"+next.isAdded()+"/"+site.team()+"/"+(site.build==null?0:site.build.health));
                }
                if (flying) passed++;
            }
            if (in.read() != -1) throw new AssertionError("extra shot pair");
        }
        return passed;
    }

    static int splash(Path file) throws IOException {
        int healed = 0;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))) {
            for (int scene=0; scene<10; scene++) {
                Groups.clear();
                Vars.state = new GameState();
                Vars.world = new World();
                Vars.world.resize(40, 40).fill();
                Vars.world.beginMapLoad();
                Vars.indexer = new BlockIndexer();
                var tile = Vars.world.tile(20,20);
                var block = Vars.content.block(in.readShort());
                tile.setBlock(block, Team.sharded, 0);
                Vars.indexer.addIndex(tile);
                Vars.state.teams.updateTeamStats();
                tile.build.applyHealSuppression(1000, mindustry.graphics.Pal.sapBullet);
                for (int i=0; i<112; i++) {
                    int kind = in.readShort();
                    float x = in.readFloat(), y = in.readFloat();
                    float initial = in.readFloat(), expected = in.readFloat();
                    tile.build.health = initial;
                    var type = Vars.content.bullet(kind);
                    var bullet = Bullet.create();
                    bullet.type = type;
                    bullet.team = Team.sharded;
                    bullet.set(x,y);
                    type.createSplashDamage(bullet,x,y);
                    if (tile.build.health != expected) {
                        throw new AssertionError(block+" shot="+kind+" at "+x+","+y+" from="+initial
                            +" JAR="+tile.build.health+" Oxide="+expected);
                    }
                    if (tile.build.health > initial) healed++;
                }
            }
            if (in.read() != -1) throw new AssertionError("extra splash samples");
        }
        return healed;
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Groups.resize(-48, -48, 416, 416);
        var bad = new TreeMap<Integer, Integer>();
        int healed = 0, checks = 0, absorbed = 0;
        try (var input = new DataInputStream(new BufferedInputStream(
                Files.newInputStream(Path.of(args[0], "core-heals.bin"))))) {
            for (int i = 0; i < 288; i++) {
                var block = Vars.content.block(input.readShort());
                int kind = input.readShort();
                boolean secondary = input.readBoolean();
                float initial = input.readFloat();
                float x = input.readFloat(), y = input.readFloat();
                Groups.clear();
                Vars.state = new GameState();
                Vars.world = new World();
                Vars.world.resize(40,40).fill();
                Vars.world.beginMapLoad();
                Vars.indexer = new BlockIndexer();
                var spawn = Vars.world.tile(20,20);
                spawn.setBlock(block,Team.sharded,0);
                Vars.indexer.addIndex(spawn);
                var target = spawn;
                if (secondary) {
                    spawn.build.health -= 10;
                    target = Vars.world.tile(11,11);
                    target.setBlock(block,Team.sharded,0);
                    Vars.indexer.addIndex(target);
                }
                target.build.health = initial;
                float first = spawn.build.health;
                Vars.state.teams.updateTeamStats();
                Time.clear();
                Time.delta = 1;
                var bullet = Vars.content.bullet(kind).create(null,Team.sharded,x,y,0,16,1,1,null);
                for (int t=0; t<4; t++) {
                    Time.update();
                    Groups.bullet.updatePhysics();
                    Groups.bullet.update();
                    Groups.bullet.collide();
                    float hp = input.readFloat();
                    boolean alive = input.readBoolean();
                    checks++;
                    if (Math.abs(target.build.health - hp) > .002f || alive != bullet.isAdded()
                            || secondary && spawn.build.health != first) {
                        if (bad.merge(kind, 1, Integer::sum) == 1) {
                            System.err.printf("%s shot=%d t=%d initial=%f Rust=%f/%b JAR=%f/%b%n",
                                block,kind,t,initial,hp,alive,target.build.health,bullet.isAdded());
                        }
                    }
                }
                if (target.build.health > initial) healed++;
                if (!bullet.isAdded()) absorbed++;
            }
            if (input.read() != -1) throw new AssertionError("extra repair samples");
        }
        if (!bad.isEmpty()) throw new AssertionError("core repairs " + bad + " healed=" + healed + " stopped=" + absorbed);
        System.out.printf("OK core repairs build=%s shots=288 checks=%d healed=%d stopped=%d area=1120 repaired=%d pairs=5 through=%d%n",
            Version.buildString(),checks,healed,absorbed,splash(Path.of(args[0], "blast-heals.bin")),
            pairs(Path.of(args[0], "paired-shots.bin")));
    }
}
