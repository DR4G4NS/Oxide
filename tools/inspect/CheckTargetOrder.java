import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.entities.*;
import mindustry.game.FogControl;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Let each official spatial index select from identical, symmetric candidates. */
public final class CheckTargetOrder {
    private int cases, removals, scans;
    private final Map<String, Integer> errors = new TreeMap<>();

    private void check(DataInputStream in, String channel, int result) throws IOException {
        int got = in.readInt();
        if(got != result && errors.merge(channel, 1, Integer::sum) <= 2){
            System.err.println("case " + cases + " " + channel + " Rust=" + got + " JAR=" + result);
        }
    }

    private void scan(DataInputStream in, float x, float y) throws IOException {
        Vars.state.teams.updateTeamStats();
        var first = Units.closestEnemy(Team.sharded, x, y, 6f, unit -> true);
        var best = Units.bestEnemy(Team.sharded, x, y, 6f, unit -> true, UnitSorts.closest);
        var lock = Units.closestTarget(Team.sharded, x, y, 6f, unit -> true, b -> true);
        check(in, "closest", first.id);
        check(in, "turret", best.id);
        check(in, "free", first.id);
        check(in, "missile", lock.id());
        scans++;
    }

    private void trace(DataInputStream in) throws IOException {
        Groups.clear();
        Time.clear();
        Vars.state = new GameState();
        Vars.indexer = new BlockIndexer();
        Vars.state.rules.unitCap = 1000;
        float x = in.readFloat(), y = in.readFloat();
        int count = in.readUnsignedByte();
        Player owner = null;
        Unit first = null;
        for(int i = 0; i < count; i++){
            int id = in.readInt();
            var type = Vars.content.unit(in.readShort());
            var team = Team.get(in.readUnsignedByte());
            var u = type.create(team);
            u.set(in.readFloat(), in.readFloat());
            u.id = id;
            u.add();
            if(first == null) first = u;

            int pos = in.readInt();
            var tile = new Tile(pos >>> 16, pos & 65535, 33, 0, 0);
            Vars.world.tiles.set(tile.x, tile.y, tile);
            tile.setBlock(Vars.content.block(in.readShort()), team, 0);
            Vars.indexer.addIndex(tile);
            if(in.readBoolean()){
                var p = Player.create();
                p.team(team);
                p.unit(u);
                p.add();
                if(i == 0) owner = p;
            }
        }
        var building = Vars.indexer.findEnemyTile(Team.sharded, x, y, 48f, b -> true);
        check(in, "building", building.pos());
        scan(in, x, y);
        if(owner != null) owner.remove();
        first.remove();
        if(Groups.unit.size() != count - 1) throw new AssertionError("unit still present");
        removals++;
        scan(in, x, y);
        cases++;
    }

    static void run(String path) throws Exception {
        var test = new CheckTargetOrder();
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(path, "target-order.bin"))))){
            while(in.available() != 0) test.trace(in);
        }
        if(!test.errors.isEmpty() || test.cases != 720 || test.removals != 720 || test.scans != 1440){
            throw new AssertionError(test.cases + " cases, differences " + test.errors);
        }
        System.out.println("OK target order build=" + Version.buildString() + " cases=" + test.cases +
            " scans=" + test.scans + " removals=" + test.removals);
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckPathfinder.init(160, 128);
        Vars.collisions = new EntityCollisions();
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        Vars.fogControl = new FogControl();
        Groups.resize(-250, -250, 1900, 1600);
        run(args[0]);
    }
}
