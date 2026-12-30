import arc.Core;
import arc.mock.MockFiles;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.content.Blocks;
import mindustry.entities.EntityCollisions;
import mindustry.gen.*;
import mindustry.logic.*;

/** Run identical processor programs on a killed aircraft, a native reload,
 * an enemy processor and a map that disables ordinary unit control. */
final class CheckFallingControl {
    final Map<String, Integer> errors = new LinkedHashMap<>();
    int cases, samples, programs, owned, hits, bound, differences;
    String where;

    private void compare(String key, double rust, double jar) {
        if (rust == jar) return;
        if (errors.merge(key, 1, Integer::sum) <= 3)
            System.err.println(where + " " + key + " Oxide=" + rust + " JAR=" + jar);
        differences++;
    }

    private void issue(DataInputStream in, Unit u, Building site) throws IOException {
        String code = in.readUTF();
        if (code.isEmpty()) return;
        var exec = new LExecutor();
        exec.team = site.team;
        exec.privileged = in.readBoolean();
        exec.load(LAssembler.assemble(code, exec.privileged));
        exec.thisv.setconst(site);
        exec.optionalVar("plane").setobj(u);
        if (exec.instructions.length != code.lines().count())
            throw new AssertionError(where + " missing instruction");
        for (int i = 0; i < exec.instructions.length; i++) exec.runOnce();
        if (exec.unit.obj() != null) bound++;
        compare("bound", in.readInt(), exec.unit.obj() instanceof Unit actor ? actor.id : -1);
        for (String name : new String[]{"near","ally","site","owning","owner"}) {
            var v = exec.optionalVar(name);
            double result;
            if (v == null) result = -2;
            else if (!v.isobj) result = v.numval;
            else if (v.objval instanceof Unit unit) result = unit.id;
            else if (v.objval instanceof Building b) result = b.pos();
            else if (v.objval == null) result = -1;
            else throw new AssertionError(where + " unexpected " + name + " " + v.objval);
            if (name.equals("ally") && result >= 0) hits++;
            compare(name, in.readDouble(), result);
        }
        programs++;
    }

    void scenario(DataInputStream in, Path dir) throws Exception {
        int kind = in.readShort(), mode = in.readUnsignedByte(), id = in.readInt();
        String label = "control-" + kind + "-" + mode;
        Time.clear();
        Time.time = 0;
        Time.delta = 1;
        CheckWorldSave.load(dir.resolve(label + ".msav"));
        Unit u = Groups.unit.getByID(id);
        var tile = Vars.world.tile(14, 14);
        var site = tile.build;
        if (site == null || site.block != Blocks.microProcessor || u == null ||
                (u.health > 0) != (mode == 0) || Vars.state.rules.logicUnitControl != (mode != 3))
            throw new AssertionError(label + " setup");
        if (mode == 0) u.killed();
        arc.math.Mathf.rand.setSeed(7023 + kind * 1000 + mode);
        int start = differences;
        for (int tick = 0; ; tick++) {
            where = label + " tick=" + tick;
            if (tick == 39) tile.setAir();
            Vars.state.updateId++;
            Time.time = 1000 + tick;
            Vars.state.teams.updateTeamStats();
            if (tick > 0) u.update();
            if (in.readBoolean() != u.isAdded() || tick >= 100)
                throw new AssertionError(where + " landing");
            if (!u.isAdded()) break;
            issue(in, u, site);
            LogicAI ai = u.controller() instanceof LogicAI a ? a : null;
            if (ai != null) owned++;
            var rng = arc.math.Mathf.rand;
            if (in.readLong() != new arc.math.Rand(rng.seed0, rng.seed1).nextLong())
                compare("rng", 0, 1);
            compare("processor", in.readInt(), ai == null || ai.controller == null ? -1 : ai.controller.pos());
            compare("timer", in.readFloat(), ai == null ? -1 : ai.controlTimer);
            compare("flag", in.readDouble(), u.flag);
            compare("x", in.readFloat(), u.x);
            compare("y", in.readFloat(), u.y);
            compare("vx", in.readFloat(), u.vel.x);
            compare("vy", in.readFloat(), u.vel.y);
            compare("angle", in.readFloat(), u.rotation);
            compare("elevation", in.readFloat(), u.elevation);
            compare("health", in.readFloat(), u.health);
            compare("shield", in.readFloat(), u.shield);
            samples++;
        }
        if (differences > start) System.err.println(label + " mismatches=" + (differences - start));
        cases++;
    }

    void run(Path dir) throws Exception {
        Core.files = new MockFiles();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("control.bin"))))) {
            while (in.available() > 0) scenario(in, dir);
        }
        System.out.println("Processor flights cases=" + cases + " samples=" + samples + " programs=" + programs
            + " owned=" + owned + " bound=" + bound + " hits=" + hits + " differences=" + differences);
        if (cases != 80 || samples != 3920 || programs != 560 || owned != 1920 ||
                bound != 520 || hits != 316 || differences != 0)
            throw new AssertionError(errors);
        tasks(dir);
    }

    private int taskPrograms, taskSamples, taskHeld, taskMine, taskPlans, taskDone, taskBlocked;

    void task(DataInputStream in, Path dir, int seq) throws Exception {
        int kind = in.readShort(), mode = in.readUnsignedByte(), id = in.readInt();
        String name = "tasks-" + kind + "-" + mode;
        Time.clear();
        Time.time = 0;
        Time.delta = 1;
        CheckWorldSave.load(dir.resolve(name + ".msav"));
        var u = Groups.unit.getByID(id);
        var core = Vars.world.build(15, 20);
        var site = Vars.world.tile(20, 20);
        var processor = Vars.world.build(14, 14);
        if (core == null || processor == null || u == null || u.type.id != kind
                || (u.health > 0) != (mode >= 5)) throw new AssertionError(name + " setup");
        if (mode == 5) u.killed();
        if (mode == 12 || mode == 13) {
            Time.delta = 6.625f;
            u.updateBuildLogic();
            Time.delta = 1;
        } else if (mode == 14) {
            u.mineTimer = 46.125f;
        }
        arc.math.Mathf.rand.setSeed(2981 + seq);
        for (int tick = 0; tick <= 49; tick++) {
            where = name + " t=" + tick;
            if (mode == 12 || mode == 13)
                Time.delta = tick == 1 ? 0.375f : tick == 2 ? 1.625f : 1;
            if (tick > 0) Time.update();
            Time.time = 1000 * (seq + 1) + tick + (tick < 17 ? 0 : tick < 29 ? 72 : 150);
            Vars.state.updateId++;
            Vars.state.teams.updateTeamStats();
            if (tick > 0) u.update();
            if (u.isAdded() != (tick < 49)) throw new AssertionError(where + " landing");
            if (u.isAdded()) {
                var code = in.readUTF();
                if (!code.isEmpty()) {
                    var e = new LExecutor();
                    e.team = processor.team;
                    e.load(LAssembler.assemble(code, false));
                    e.thisv.setconst(processor);
                    e.optionalVar("plane").setobj(u);
                    var depot = e.optionalVar("depot");
                    if (depot != null) depot.setobj(core);
                    if (e.instructions.length != 2) throw new AssertionError(where + " program");
                    e.runOnce();
                    e.runOnce();
                    compare("bound", in.readInt(), e.unit.obj() instanceof Unit unit ? unit.id : -1);
                    taskPrograms++;
                    if (mode == 5 && !(u.controller() instanceof LogicAI)) taskBlocked++;
                }
                if (mode >= 6 && tick == 0) u.killed();
                compare("logic", in.readBoolean() ? 1 : 0, u.controller() instanceof LogicAI ? 1 : 0);
                compare("ore", in.readInt(), u.mineTile == null ? -1 : u.mineTile.pos());
                compare("mined", in.readFloat(), u.mineTimer);
                compare("stack", in.readShort(), u.stack.item.id);
                compare("amount", in.readInt(), u.stack.amount);
                compare("order", in.readInt(), u.buildPlan() == null ? -1 : u.buildPlan().tile().pos());
                compare("break", in.readBoolean() ? 1 : 0, u.buildPlan() != null && u.buildPlan().breaking ? 1 : 0);
                compare("x", in.readFloat(), u.x);
                compare("y", in.readFloat(), u.y);
                compare("vx", in.readFloat(), u.vel.x);
                compare("vy", in.readFloat(), u.vel.y);
                compare("angle", in.readFloat(), u.rotation);
                compare("elevation", in.readFloat(), u.elevation);
                if (u.stack.amount > 0) taskHeld++;
                if (u.mineTile != null) taskMine++;
                if (u.buildPlan() != null) taskPlans++;
            }
            compare("copper", in.readInt(), core.items.get(mindustry.content.Items.copper));
            compare("lead", in.readInt(), core.items.get(mindustry.content.Items.lead));
            compare("site", in.readShort(), site.blockID());
            compare("progress", in.readFloat(),
                site.build instanceof mindustry.world.blocks.ConstructBlock.ConstructBuild b ? b.progress : 0);
            if (tick == 49 && ((mode == 0 || mode == 7 || mode == 10 || mode == 12) && site.block() == Blocks.copperWall
                    || (mode == 1 || mode == 8 || mode == 13) && site.block() == Blocks.air)) taskDone++;
            taskSamples++;
        }
    }

    void tasks(Path dir) throws Exception {
        Vars.fogControl = new mindustry.game.FogControl();
        int n = 0, original = differences;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("tasks.bin"))))) {
            while (in.available() > 0) task(in, dir, n++);
        }
        System.out.println("Processor tasks saves=" + n + " samples=" + taskSamples + " programs=" + taskPrograms
            + " held=" + taskHeld + " mining=" + taskMine + " plans=" + taskPlans + " completed=" + taskDone
            + " rejected=" + taskBlocked + " differences=" + (differences - original));
        if (original != differences || n != 163 || taskSamples != 8150 || taskPrograms != 847
                || taskHeld != 1765 || taskMine != 1247 || taskPlans != 1065 || taskDone != 68 || taskBlocked != 140)
            throw new AssertionError("task coverage or mismatches " + errors);
    }


    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]);
        mindustry.core.Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods = new mindustry.mod.Mods();
        Vars.collisions = new EntityCollisions();
        new CheckFallingControl().run(dir);
    }
}
