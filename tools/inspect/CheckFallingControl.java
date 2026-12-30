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
