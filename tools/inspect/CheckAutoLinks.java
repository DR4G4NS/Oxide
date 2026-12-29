import arc.math.geom.QuadTree;
import arc.math.geom.Rect;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.GameState;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.gen.Groups;
import mindustry.logic.LExecutor;
import mindustry.logic.LVar;
import mindustry.logic.TileLayer;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.BuildPayload;

/** Compare ordered power modules after vanilla placement, removal,
 * manual disconnection and payload relocation. */
public final class CheckAutoLinks {
    static int scenes, steps, readings, linked, drops, removed, edits;
    static Map<String,Integer> errors = new LinkedHashMap<>();

    static LVar number(int value) {
        var v = new LVar("n");
        v.setnum(value);
        return v;
    }

    static void replay(DataInputStream in) throws IOException {
        Groups.clear();
        Time.clear();
        Vars.state = new GameState();
        Vars.world.setGenerating(true);
        Vars.world.resize(40, 40);
        for (int y = 0; y < 40; y++) for (int x = 0; x < 40; x++)
            Vars.world.tiles.set(x, y, new Tile(x, y, 33, 0, 0));
        var team = Team.sharded;
        team.data().buildingTree = new QuadTree<>(new Rect(0, 0, 320, 320));
        BuildPayload payload = null;
        StringJoiner history = new StringJoiner(" ");
        int n = in.readUnsignedByte();
        for (int step = 0; step < n; step++) {
            int action = in.readUnsignedByte();
            Tile tile = Vars.world.tile(in.readInt());
            int arg = in.readShort();
            var block = Vars.content.block(arg);
            history.add((action == 0 ? block.name : "#" + action) + "@" + tile.x + "," + tile.y);
            switch (action) {
                case 0 -> {
                    tile.setBlock(block, team, 0);
                    tile.build.updateProximity();
                    Vars.indexer.addIndex(tile);
                    tile.build.placed();
                }
                case 6 -> {
                    var what = new LVar("block");
                    what.setobj(block);
                    var before = tile.build;
                    new LExecutor.SetBlockI(number(tile.x), number(tile.y), what,
                        number(team.id), number(0), TileLayer.block).run(null);
                    if (tile.build != before) {
                        tile.build.updateProximity();
                        Vars.indexer.addIndex(tile);
                        edits++;
                    }
                }
                case 1 -> {
                    Vars.indexer.removeIndex(tile);
                    tile.remove();
                    removed++;
                }
                case 2 -> {
                    var b = tile.build;
                    b.pickedUp();
                    Vars.indexer.removeIndex(tile);
                    tile.remove();
                    b.afterPickedUp();
                    payload = new BuildPayload(b);
                }
                case 3 -> {
                    payload.place(tile);
                    tile.build.updateProximity();
                    Vars.indexer.addIndex(tile);
                    drops++;
                }
                case 4 -> tile.build.configured(null, new arc.math.geom.Point2[0]);
                case 5 -> tile.build.changeTeam(Team.get(arg));
                default -> throw new AssertionError("action " + action);
            }
            int count = in.readUnsignedByte();
            for (int k = 0; k < count; k++) {
                Building b = Vars.world.build(in.readInt());
                int[] rust = new int[in.readUnsignedByte()];
                for (int i = 0; i < rust.length; i++) rust[i] = in.readInt();
                int[] actual = b.power.links.toArray();
                if (!Arrays.equals(rust, actual)) {
                    String kind = action == 0 ? (step >= 12 ? "ties" : "build" + step) : "operation" + action;
                    if (errors.merge(kind, 1, Integer::sum) <= 5)
                        System.err.println(kind + " scene=" + scenes + " " + history + " " + b.block +
                            "@" + b.tileX() + "," + b.tileY() + " rust=" + Arrays.toString(rust) + " JAR=" + Arrays.toString(actual));
                }
                readings++;
                linked += actual.length;
            }
            steps++;
        }
        scenes++;
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        var dir = Path.of(args[0]);
        CheckWorldSave.setup(dir);
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("auto-links.bin"))))) {
            while (in.available() > 0) replay(in);
        }
        String summary = "auto links build=" + Version.buildString() + " grids=" + scenes +
            " steps=" + steps + " readings=" + readings + " connected=" + linked + " drops=" + drops + " removed=" + removed + " edits=" + edits;
        if (!errors.isEmpty()) throw new AssertionError(summary + " mismatches=" + errors);
        System.out.println("OK " + summary);
    }
}
