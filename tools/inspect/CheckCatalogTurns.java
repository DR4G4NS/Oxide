import arc.Core;
import arc.Events;
import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.EventType.UnitSpawnEvent;
import mindustry.gen.Groups;
import mindustry.gen.Player;
import mindustry.world.blocks.storage.CoreBlock;

/** Compare live Logic.update with an equally long Oxide trace of the original MSAV. */
public final class CheckCatalogTurns {
    static void setup(Path root) throws Exception {
        Core.files = new arc.mock.MockFiles();
        mindustry.graphics.CacheLayer.init();
        CheckWorldSave.setup(root);
        Core.settings.setJson(mindustry.io.JsonIO.json);
        Core.graphics = new arc.mock.MockGraphics() {
            @Override public float getDeltaTime() { return 1f / 60f; }
        };
        Vars.bases = new mindustry.ai.BaseRegistry();
        Vars.bases.load();
        mindustry.content.Loadouts.load();
        Vars.collisions = new mindustry.entities.EntityCollisions();
        Vars.fogControl = new mindustry.game.FogControl();
        Vars.asyncCore = new mindustry.async.AsyncCore();
        Vars.universe = new mindustry.game.Universe();
        Vars.logicVars = new mindustry.logic.GlobalVars();
        Vars.logicVars.init();
        Vars.netClient = new NetClient();
        Vars.mods = new mindustry.mod.Mods();
        Vars.netServer = new NetServer();
        Time.setDeltaProvider(() -> 1f);
    }

    static void compare(DataInputStream in, List<Short> spawns, int step) throws IOException {
        var game = Vars.state;
        double tick = in.readDouble();
        float timer = in.readFloat();
        int wave = in.readInt();
        float countdown = in.readFloat();
        boolean over = in.readBoolean();
        if (game.tick != tick || Time.time != timer || game.wave != wave
                || game.wavetime != countdown || game.gameOver != over) {
            throw new AssertionError("step " + step + " tick/interval/wave/countdown/over expected "
                + game.tick + "/" + Time.time + "/" + game.wave + "/" + game.wavetime + "/" + game.gameOver
                + " received " + tick + "/" + timer + "/" + wave + "/" + countdown + "/" + over);
        }
        int n = in.readInt();
        if (n != spawns.size())
            throw new AssertionError("step " + step + " wave spawns " + spawns + " vs count " + n);
        for (int i = 0; i < n; i++) {
            short type = in.readShort();
            if (spawns.get(i) != type)
                throw new AssertionError("step " + step + " spawn " + i + " expected " + spawns + " received " + type);
        }
    }

    static int compareShips(DataInputStream in) throws IOException {
        var types = new HashSet<Short>();
        for (var block : Vars.content.blocks()) {
            if (block instanceof CoreBlock core) types.add(core.unitType.id);
        }
        var ships = new ArrayList<Integer>();
        for (var u : Groups.unit) {
            if (types.contains(u.type.id)) ships.add(u.team.id << 16 | u.type.id);
        }
        Collections.sort(ships);
        int count = in.readInt();
        if (count != ships.size())
            throw new AssertionError("core ships " + ships + " vs count " + count);
        for (int expected : ships) {
            int actual = in.readUnsignedByte() << 16 | in.readUnsignedShort();
            if (expected != actual)
                throw new AssertionError("core ship team/type " + expected + " vs " + actual);
        }
        if (in.read() != -1) throw new IOException("trailing turns");
        return count;
    }

    static DataInputStream grid(Path root, int i) throws IOException {
        var stream = new DataInputStream(new ByteArrayInputStream(Files.readAllBytes(root.resolve(i + ".grid"))));
        var members = Vars.world.build(158,171).power.graph.all;
        if (members.size != 1156) throw new AssertionError("grid size " + members.size);
        for (int j = 0; j < members.size; j++) {
            int rust = stream.readInt(), jar = members.get(j).pos();
            if (rust != jar) throw new AssertionError("grid member " + j + " Rust=" + rust + " JAR=" + jar);
        }
        return stream;
    }

    static void gridStep(DataInputStream in, int step) throws IOException {
        var module = Vars.world.build(158,171).power;
        var graph = module.graph;
        float demand = in.readFloat(), bank = in.readFloat(), status = in.readFloat();
        if (demand != graph.getLastScaledPowerOut() * 60f || bank != graph.getLastPowerStored() || status != module.status) {
            throw new AssertionError("grid step " + step + " Rust=" + demand + "/" + bank + "/" + status
                + " JAR=" + (graph.getLastScaledPowerOut() * 60f) + "/" + graph.getLastPowerStored() + "/" + module.status);
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        var root = Path.of(args[0]);
        String selection = Objects.requireNonNull(System.getenv("OXIDE_ACTIVE_CHECKPOINTS"));
        var paths = Files.readAllLines(root.resolve("catalog.txt"));
        if (paths.size() != 114 || !Files.readString(root.resolve("catalog.profile")).equals(Version.buildString()))
            throw new AssertionError("catalog profile");
        setup(root);
        var production = args.length > 1 ? new TraceCatalogProduction() : null;
        var spawns = new ArrayList<Short>();
        Events.on(UnitSpawnEvent.class, event -> spawns.add(event.unit.type.id));
        int checked = 0, deployed = 0, ships = 0, projectors = 0, verified = 0, flightSamples = 0, gridSteps = 0;
        for (int i = 0; i < paths.size(); i++) {
            if (!selection.equals("all") && !selection.equals(paths.get(i))) continue;
            try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(root.resolve(i + ".turns"))))) {
                // Each Rust input starts with a new server, with no time
                // inherited from any of the other stock maps.
                Time.clear();
                Time.setInternalTime(0);
                Vars.player = Player.create();
                CheckWorldSave.load(root.resolve(i + ".msav"));
                Vars.player = null;
                Path identity = root.resolve(i + ".identities");
                boolean recording = production != null && "1".equals(System.getenv("OXIDE_RECORD_IDENTITIES"));
                if (recording || Files.exists(identity)) {
                    Path out = recording ? Path.of(args[1], "identities", i + ".bin") : null;
                    verified += TraceCatalogProduction.contacts(identity, out, paths.get(i));
                }
                if ("1".equals(System.getenv("OXIDE_MATCH_PROJECTORS")))
                    projectors += TraceCatalogProduction.matchCharges(root.resolve(i + ".charges"), (i + 1L) * 5);
                var grid = Files.exists(identity) && "1".equals(System.getenv("OXIDE_MATCH_PROJECTORS"))
                    && paths.get(i).equals("maps/serpulo/hidden/76.msav") ? grid(root, i) : null;
                var flights = "1".equals(System.getenv("OXIDE_COMPARE_FLIGHTS"))
                    ? new CheckMapFlights(root.resolve(i + ".flights"), paths.get(i), (i + 1L) * 5) : null;
                Vars.state.set(GameState.State.playing);
                Mathf.rand.setSeed((i + 1L) * 5);
                for (int step = 1; step <= 420; step++) {
                    spawns.clear();
                    Vars.asyncCore.begin();
                    Vars.logic.update();
                    Vars.asyncCore.end();
                    compare(in, spawns, step);
                    if (grid != null) {
                        gridStep(grid, step);
                        gridSteps++;
                    }
                    if (flights != null) flights.observe(step);
                    deployed += spawns.size();
                }
                if (grid != null && grid.read() != -1) throw new AssertionError("extra power samples");
                if (flights != null) flightSamples += flights.finish();
                ships += compareShips(in);
                if (production != null) production.observe(i);
                checked++;
            } catch (Exception | AssertionError failure) {
                throw new AssertionError("turns " + paths.get(i), failure);
            }
        }
        if (checked != (selection.equals("all") ? 114 : 1)) throw new AssertionError("selection " + selection);
        if (production != null) production.write(Path.of(args[1]), root, paths);
        System.out.println("OK catalog turns build=" + Version.buildString() + " maps=" + checked
            + " ticks=" + (checked * 420) + " deployments=" + deployed + " coreShips=" + ships
            + " matchedProjectors=" + projectors + " verifiedIdentities=" + verified + " flightSamples=" + flightSamples + " gridSteps=" + gridSteps);
    }
}
