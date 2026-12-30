import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Items;
import mindustry.entities.EntityCollisions;
import mindustry.gen.*;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;

/** Load Rust saves with ongoing work and run the delegated controller
 * to impact, keeping the core's receipt and the physical stack separate. */
final class CheckFallingWork {
    private int cases, samples, mining, returned, plans, built, shots, differences;
    private final Map<String, Integer> errors = new LinkedHashMap<>();
    private String where;

    void compare(String key, double rust, double jar) {
        if (rust == jar) return;
        if (errors.merge(key,1,Integer::sum) <= 3)
            System.err.println(where + " " + key + " Rust=" + rust + " JAR=" + jar);
        differences++;
    }

    void scenario(DataInputStream in, Path dir, int route) throws Exception {
        boolean falling = route == 0 || route == 3;
        int kind = in.readShort(), command = in.readUnsignedByte(), mode = in.readUnsignedByte();
        int id = in.readInt();
        long seed = in.readLong();
        String name = "work-" + route + "-" + kind + "-" + command + "-" + mode;
        Time.clear();
        Time.time = 0;
        Time.delta = 1;
        CheckWorldSave.load(dir.resolve(name + ".msav"));
        Unit u = Groups.unit.getByID(id);
        // Each MSAV starts a new server. ConstructBlock throttles pitch
        // changes with a static wall clock even in headless mode.
        for (String key : new String[]{"lastTime", "lastPlayed"}) {
            var clock = mindustry.world.blocks.ConstructBlock.class.getDeclaredField(key);
            clock.setAccessible(true);
            clock.setLong(null, 0);
        }
        var core = Vars.world.build(20,20);
        if (core == null || u == null || u.type.id != kind || u.dead || (u.health <= 0) != falling ||
                !u.isCommandable() || u.command().currentCommand().id != command)
            throw new AssertionError(name + " controller");
        boolean far = (command == 1 && mode == 1) || ((command == 2 || command == 3) && mode == 3);
        var site = far ? Vars.world.tile(34,28) : Vars.world.tile(16,20);
        var counter = CheckPlayerQueue.buildCounter(u);
        int previous = core.items.get(Items.lead);
        int before = differences;
        Vars.player.team(u.team);
        Vars.player.name = "worker";
        Mathf.rand.setSeed(seed);
        for (int tick = 0; tick <= 49; tick++) {
            where = name + " t=" + tick;
            if (command == 1 && mode == 3 && (tick == 17 || tick == 29)) {
                site.build.health = tick == 17 ? 25f : site.build.maxHealth;
                Vars.indexer.notifyHealthChanged(site.build);
            }
            if (tick > 0) {
                Time.update();
                Time.time = 1000 + tick;
                Vars.state.updateId++;
                Vars.state.teams.updateTeamStats();
                if (route >= 2 && (tick == 3 || tick == 11 || tick == 12 || tick == 21 || tick == 31 || tick == 34)) {
                    int next = tick == 11 || tick == 31 ? 0 : command;
                    mindustry.input.InputHandler.setUnitCommand(Vars.player, new int[]{id}, Vars.content.unitCommands().get(next));
                    if (u.command().currentCommand().id != next) throw new AssertionError(where + " command");
                }
                u.update();
            }
            if (u.isAdded() != (!falling || tick < 49)) throw new AssertionError(where + " landing");
            if (u.isAdded()) {
                compare("x",in.readFloat(),u.x);
                compare("y",in.readFloat(),u.y);
                compare("vx",in.readFloat(),u.vel.x);
                compare("vy",in.readFloat(),u.vel.y);
                compare("heading",in.readFloat(),u.rotation);
                compare("altitude",in.readFloat(),u.elevation);
                compare("timer",in.readFloat(),u.mineTimer);
                compare("credit",in.readFloat(),counter.getFloat(u));
                compare("ore",in.readInt(),u.mineTile == null ? -1 : u.mineTile.pos());
                compare("item",in.readShort(),u.stack.item.id);
                compare("amount",in.readInt(),u.stack.amount);
                compare("plan",in.readInt(),u.buildPlan() == null ? -1 : u.buildPlan().tile().pos());
                compare("shoot",in.readBoolean()?1:0,u.isShooting?1:0);
                compare("aimX",in.readFloat(),u.isShooting ? u.aimX : 0f);
                compare("aimY",in.readFloat(),u.isShooting ? u.aimY : 0f);
                if (u.isShooting) shots++;
                if (u.mineTile != null) mining++;
                if (u.buildPlan() != null) plans++;
            }
            var rng = Mathf.rand;
            if (in.readLong() != new arc.math.Rand(rng.seed0, rng.seed1).nextLong())
                compare("rng", 0, 1);
            int lead = core.items.get(Items.lead);
            compare("copper",in.readInt(),core.items.get(Items.copper));
            compare("lead",in.readInt(),lead);
            compare("site",in.readShort(),site.blockID());
            compare("progress",in.readFloat(),site.build instanceof ConstructBuild c ? c.progress : 0);
            compare("built",in.readInt(),Vars.state.stats.buildingsBuilt);
            compare("objective",in.readInt(),Vars.state.stats.getPlaced(mindustry.content.Blocks.copperWall));
            if (lead > previous) returned += lead - previous;
            previous = lead;
            samples++;
        }
        if (command >= 2 && command <= 3 && site.blockID() == 216) built++;
        if (differences > before) System.err.println(name + " differences=" + (differences-before));
        cases++;
    }

    record Totals(int cases, int samples, int mining, int returned, int plans, int built, int shots) {}

    void verify(String label, Totals expected) {
        var actual = new Totals(cases, samples, mining, returned, plans, built, shots);
        System.out.println("Work " + label + " " + actual + " differences=" + differences);
        if (differences != 0) throw new AssertionError(label + " " + errors);
        if (!expected.equals(actual)) throw new AssertionError(label + " expected " + expected);
    }

    static void run(Path dir) throws Exception {
        var groups = new CheckFallingWork[4];
        Arrays.setAll(groups, i -> new CheckFallingWork());
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("work.bin"))))) {
            while (in.available() > 0) {
                int route = in.readUnsignedByte();
                groups[route].scenario(in, dir, route);
            }
        }
        groups[0].verify("descent", new Totals(92, 4600, 897, 520, 1394, 35, 335));
        groups[1].verify("flight", new Totals(92, 4600, 917, 520, 1408, 35, 307));
        groups[2].verify("switch-flight", new Totals(46, 2300, 333, 0, 118, 6, 138));
        groups[3].verify("switch-descent", new Totals(46, 2300, 325, 0, 117, 6, 124));
    }

    public static void main(String[] args) throws Exception {
        var dir = Path.of(args[0]);
        mindustry.core.Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods = new mindustry.mod.Mods();
        Vars.collisions = new EntityCollisions();
        Vars.fogControl = new mindustry.game.FogControl();
        run(dir);
    }
}
