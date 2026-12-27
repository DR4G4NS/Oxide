import arc.Core;
import java.io.*;
import java.nio.file.*;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.TimeUnit;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.*;
import mindustry.world.blocks.defense.Door.DoorBuild;

/** Compare all field weights and next tiles on a live official world.
 * Use Pathfinder's synchronous preload to avoid observing a partial worker update. */
public final class CheckPathfinder {
    private static final class Field extends Pathfinder.PositionTarget {
        Field(int type, int teamId, Tile target) {
            super(target);
            team = Team.get(teamId);
            cost = Pathfinder.costTypes.get(type);
            refreshRate = 0;
        }

        boolean canEnter(int index) {
            return passable(index);
        }
    }

    static void init(int width, int height) throws Exception {
        Vars.headless = true;
        Core.app = new arc.mock.MockApplication();
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new GameState();
        Vars.content.init();
        Vars.world = new World();
        Vars.net = new Net(null);
        Vars.player = Player.create();
        Groups.init();
        Vars.indexer = new BlockIndexer();
        Vars.controlPath = new ControlPathfinder();
        Vars.pathfinder = new Pathfinder();
        Vars.world.resize(width, height).fill();
        Vars.world.beginMapLoad();
        for (var name : new String[]{"wwidth", "wheight"}) {
            var field = Pathfinder.class.getDeclaredField(name);
            field.setAccessible(true);
            field.setInt(null, name.equals("wwidth") ? width : height);
        }
    }

    // Run one complete path worker cycle between entity ticks. The live
    // worker has a wall-clock budget that would make replay nondeterministic.
    static void work()throws Exception{
        var owner=Vars.controlPath.getClass();
        var queue=owner.getDeclaredField("queue");
        queue.setAccessible(true);
        ((arc.util.TaskQueue)queue.get(Vars.controlPath)).run();
        var fields=owner.getDeclaredField("fields");
        fields.setAccessible(true);
        var map=(arc.struct.LongMap<?>)fields.get(Vars.controlPath);
        for(Object field:map.values()){
            var update=owner.getDeclaredMethod("updateFields",field.getClass(),long.class);
            update.setAccessible(true);
            update.invoke(Vars.controlPath,field,Long.MAX_VALUE);
        }
    }

    private static Object pending(String name) throws Exception {
        var field = ControlPathfinder.class.getDeclaredField(name);
        field.setAccessible(true);
        return field.get(Vars.controlPath);
    }

    // Destruction invalidates existing routes. Let the original worker
    // rebuild clusters and issue replacement requests at a replay barrier.
    // Read its private sets on the worker itself, never concurrently.
    static void refresh() throws Exception {
        var changes = (arc.struct.IntSet)pending("clustersToUpdate");
        var inner = (arc.struct.IntSet)pending("clustersToInnerUpdate");
        var paths = (arc.struct.ObjectSet<?>)pending("invalidRequests");
        var queue = (arc.util.TaskQueue)pending("queue");
        var worker = new Thread(Vars.controlPath, "control-replay");
        var previous = Vars.state.getState();
        Vars.state.set(GameState.State.playing);
        worker.setDaemon(true);
        worker.start();
        try {
            long limit = System.nanoTime() + TimeUnit.SECONDS.toNanos(15);
            while (true) {
                var complete = new CompletableFuture<Boolean>();
                queue.post(() -> complete.complete(changes.size == 0 && inner.size == 0 && paths.size == 0));
                if (complete.get(limit - System.nanoTime(), TimeUnit.NANOSECONDS)) break;
            }
        } finally {
            worker.interrupt();
            worker.join(5000);
            Vars.state.set(previous);
            if (worker.isAlive()) throw new AssertionError("Control path worker did not stop");
        }
        work();
    }

    static void pack() throws Exception {
        int[] tiles = new int[Vars.world.width() * Vars.world.height()];
        var field = Pathfinder.class.getDeclaredField("tiles");
        field.setAccessible(true);
        field.set(Vars.pathfinder, tiles);
        for (int i = 0; i < tiles.length; i++) {
            tiles[i] = Vars.pathfinder.packTile(Vars.world.tiles.geti(i));
        }
    }

    static Field preload(int type, int teamId, Tile target) throws Exception {
        var field = new Field(type, teamId, target);
        var preload = Pathfinder.class.getDeclaredMethod("preloadPath", Pathfinder.Flowfield.class);
        preload.setAccessible(true);
        preload.invoke(Vars.pathfinder, field);
        if (!field.hasCompleteWeights() || !field.hasTargets()) {
            throw new AssertionError("incomplete Pathfinder field");
        }
        return field;
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        String name = "pathfinder-" + Version.buildString() + ".bin";
        try (var in = new DataInputStream(Files.newInputStream(Path.of(args[0], name)))) {
            int w = in.readInt(), h = in.readInt();
            init(w, h);
            for (int i = 0; i < w*h; i++) {
                var tile = Vars.world.tiles.geti(i);
                tile.setFloor(Vars.content.block(in.readShort()).asFloor());
                tile.setBlock(Vars.content.block(in.readShort()));
                tile.data = in.readByte();
            }
            int buildings = in.readInt();
            for (int i = 0; i < buildings; i++) {
                var tile = Vars.world.tile(in.readInt());
                tile.setBlock(Vars.content.block(in.readShort()), Team.get(in.readUnsignedByte()), 0);
                tile.build.health = in.readFloat();
                boolean open = in.readBoolean();
                if (tile.build instanceof DoorBuild door) door.open = open;
            }
            var farRay = ControlPathfinder.class.getDeclaredMethod("raycast", int.class,
                Pathfinder.PathCost.class, int.class, int.class, int.class, int.class);
            var nearRay = ControlPathfinder.class.getDeclaredMethod("raycastRect", int.class, float.class,
                float.class, float.class, float.class, int.class, Pathfinder.PathCost.class,
                int.class, int.class, int.class, int.class, float.class);
            farRay.setAccessible(true);
            nearRay.setAccessible(true);
            int fields = in.readInt(), errors = 0, moves = 0, clear = 0;
            for (int i = 0; i < fields; i++) {
                int type = in.readUnsignedByte();
                var unit = Vars.content.unit(in.readShort());
                int team = in.readUnsignedByte();
                var cost = ControlPathfinder.costTypes.get(unit.pathCostId);
                var probe = unit.constructor.get();
                probe.hitSize(unit.hitSize);
                var box = new arc.math.geom.Rect();
                probe.hitboxTile(box);
                Tile goal = Vars.world.tile(in.readInt());
                Vars.state.rules.coreCapture = in.readBoolean();
                boolean refresh = in.readBoolean();
                pack();
                var field = preload(type, team, goal);
                if (refresh) {
                    var update = Pathfinder.class.getDeclaredMethod("updateTargets", Pathfinder.Flowfield.class);
                    var expand = Pathfinder.class.getDeclaredMethod("updateFrontier", Pathfinder.Flowfield.class, long.class);
                    update.setAccessible(true);
                    expand.setAccessible(true);
                    update.invoke(Vars.pathfinder, field);
                    expand.invoke(Vars.pathfinder, field, -1L);
                }
                int fieldErrors = 0;
                for (int pos = 0; pos < w*h; pos++) {
                    var tile = Vars.world.tiles.geti(pos);
                    int weight = in.readInt();
                    boolean canEnter = in.readBoolean();
                    int step = in.readInt();
                    int control = in.readInt();
                    int expected = cost.getCost(team, Vars.pathfinder.get(tile.x, tile.y));
                    float dx = in.readFloat(), dy = in.readFloat();
                    boolean visible = in.readBoolean();
                    int endX = World.toTile(dx), endY = World.toTile(dy);
                    boolean direct = !(boolean)(tile.within(dx, dy, Vars.tilesize * 2.5f)
                        ? nearRay.invoke(null, expected, tile.worldx(), tile.worldy(), dx, dy, team, cost,
                            tile.x, tile.y, endX, endY, Vars.tilesize + box.height)
                        : farRay.invoke(null, team, cost, tile.x, tile.y, endX, endY));
                    if (direct) clear++;
                    if (control != expected || visible != direct) {
                        if (fieldErrors++ < 2) System.err.printf(
                            "unit=%s team=%d pos=(%d,%d) to=(%f,%f) control=%d/%d clear=%b/%b%n",
                            unit.name, team, tile.x, tile.y, dx, dy, control, expected, visible, direct);
                        errors++;
                    }
                    int actual = field.getNextTile(tile).array();
                    if (actual != pos) moves++;
                    if (field.completeWeights[pos] != weight || canEnter != field.canEnter(pos) || actual != step) {
                        if (fieldErrors++ < 2) System.err.printf(
                            "type=%d team=%d goal=%d pos=%d (%d,%d) weight=%d/%d pass=%b/%b step=%d/%d%n",
                            type, team, goal.array(), pos, tile.x, tile.y, weight, field.completeWeights[pos],
                            canEnter, field.canEnter(pos), step, actual);
                        errors++;
                    }
                }
            }
            if (in.read() != -1 || fields < 12 || moves <= w*h || clear <= w*h || errors != 0) {
                throw new AssertionError("Pathfinder fields=" + fields + " moves=" + moves + " errors=" + errors);
            }
            System.out.printf("OK Pathfinder + ControlPathfinder live fields=%d cells=%d moves=%d clear=%d%n", fields, fields*w*h, moves, clear);
        }
    }
}
