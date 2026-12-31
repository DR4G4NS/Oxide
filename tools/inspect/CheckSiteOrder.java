import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.*;
import mindustry.gen.Groups;
import mindustry.world.Tile;

/** Drive BlockIndexer with placement, withdrawal, replacement and team changes. */
public final class CheckSiteOrder {
    private int cases, edits, errors, turns;

    private void trace(DataInputStream in) throws IOException {
        Groups.clear();
        Time.clear();
        Vars.state = new GameState();
        Vars.indexer = new BlockIndexer();
        float x = in.readFloat(), y = in.readFloat();
        int steps = in.readUnsignedByte();
        var bullet = mindustry.gen.Bullet.create();
        bullet.type = mindustry.content.UnitTypes.gamma.weapons.first().bullet;
        bullet.type.homingPower = 9f;
        bullet.type.homingDelay = -1f;
        bullet.type.homingRange = 48f;
        bullet.team = Team.sharded;
        bullet.set(13f, 31f);
        bullet.aimX = x;
        bullet.aimY = y;
        var live = new java.util.HashSet<Integer>();
        for(int step = 0; step < steps; step++){
            int pos = in.readInt(), block = in.readShort();
            var team = Team.get(in.readUnsignedByte());
            Tile tile;
            if(live.contains(pos)){
                tile = Vars.world.tile(pos);
                if(block >= 0) Vars.indexer.removeIndex(tile);
            }else{
                tile = new Tile(pos >>> 16, pos & 65535, 33, 0, 0);
                Vars.world.tiles.set(tile.x, tile.y, tile);
            }
            if(block < 0){
                tile.build.changeTeam(team);
            }else{
                tile.setBlock(Vars.content.block(block), team, 0);
                if(tile.build != null){
                    Vars.indexer.addIndex(tile);
                    live.add(pos);
                }else{
                    live.remove(pos);
                }
            }

            var chosen = Vars.indexer.findEnemyTile(Team.sharded, x, y, 48f, b -> true);
            int reference = chosen == null ? -1 : chosen.pos();
            int rust = in.readInt();
            if(rust != reference && ++errors <= 12){
                System.err.println("layout=" + cases + " step=" + step + " Rust=" + rust + " JAR=" + reference);
            }
            for(int i = 0; i < 2; i++){
                bullet.type.healPercent = i == 0 ? 0f : 2f;
                bullet.vel.set(-1f, -1f);
                bullet.type.updateHoming(bullet);
                float want = bullet.angleTo(in.readFloat(), in.readFloat());
                float actual = bullet.rotation();
                boolean mismatch = !Float.isFinite(actual) || arc.math.Angles.angleDist(want, actual) > 0.04f;
                turns++;
                if(mismatch && ++errors <= 12){
                    System.err.println("layout=" + cases + " step=" + step + " repair=" + i + " Rust=" + want + " JAR=" + actual);
                }
            }
            edits++;
        }
        cases++;
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        var root = Path.of(args[0]);
        CheckWorldSave.setup(root);
        CheckWorldSave.load(root.resolve("site-order.msav"));
        var target = Vars.indexer.findEnemyTile(Team.sharded, 128f, 128f, 48f, b -> true);
        if(target == null || target.tileX() != 13 || target.tileY() != 12){
            throw new AssertionError("native map order " + target);
        }
        Vars.world.resize(40, 40).fill();
        Vars.world.beginMapLoad();
        Vars.collisions = new EntityCollisions();
        Groups.resize(-250, -250, 820, 820);
        var test = new CheckSiteOrder();
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0], "site-order.bin"))))){
            while(in.available() != 0) test.trace(in);
        }
        if(test.errors != 0 || test.cases != 432 || test.edits != 8208 || test.turns != 16416){
            throw new AssertionError(test.cases + " layouts " + test.edits + " edits " + test.errors + " differences");
        }
        System.out.println("OK site order build=" + Version.buildString() + " layouts=" + test.cases + " edits=" + test.edits + " turns=" + test.turns + " native=1");
    }
}
