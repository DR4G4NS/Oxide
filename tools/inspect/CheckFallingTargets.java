import arc.math.geom.Vec2;
import arc.util.Time;
import java.io.*;
import java.nio.file.Files;
import java.nio.file.Path;
import mindustry.Vars;
import mindustry.ai.types.CommandAI;
import mindustry.entities.EntityCollisions;
import mindustry.entities.Units;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.input.InputHandler;

/** A falling body can still appear in Groups.unit with either value of
 * the transient death flag. Compare command reception and normal scans. */
final class CheckFallingTargets {
    private final int[] reports = new int[8];
    private int mode, cases, samples, active, queued, found, differences;
    private String context;
    private CheckFallingLogic logic;
    private java.lang.reflect.Method finish;

    private void compare(String field, double actual, double expected) {
        if (actual == expected) return;
        if (++reports[mode] <= 6) {
            System.err.println(context + " " + field + " Oxide=" + actual + " JAR=" + expected);
        }
        differences++;
    }

    private void check(DataInputStream in, CommandAI ai) throws IOException {
        compare("attack", in.readInt(), ai.attackTarget == null ? -1 : ai.attackTarget.id());
        compare("x", in.readFloat(), ai.targetPos == null ? -1 : ai.targetPos.x);
        compare("y", in.readFloat(), ai.targetPos == null ? -1 : ai.targetPos.y);
        compare("queue", in.readUnsignedByte(), ai.commandQueue.size);
        compare("queued id", in.readInt(), ai.commandQueue.any() &&
            ai.commandQueue.first() instanceof Unit other ? other.id : -1);
        if (ai.attackTarget != null) active++;
        queued += ai.commandQueue.size;
        for (int bits = 1; bits <= 3; bits++) {
            boolean air = (bits & 1) != 0, ground = (bits & 2) != 0;
            Unit closest = Units.closestEnemy(Team.sharded, 80, 160, 210, u -> u.checkTarget(air, ground));
            compare("scan " + bits, in.readInt(), closest == null ? -1 : closest.id);
            if (closest != null) found++;
        }
        samples++;
    }

    private void scenario(DataInputStream in, Path dir) throws Exception {
        int type = in.readShort();
        mode = in.readUnsignedByte();
        int actor = in.readInt(), foeId = in.readInt();
        String name = "flight-" + type + "-" + mode;
        Time.clear();
        Time.time = 0f;
        CheckWorldSave.load(dir.resolve(name + ".msav"));
        Unit unit = Groups.unit.getByID(actor), foe = Groups.unit.getByID(foeId);
        if (unit == null || foe == null || foe.dead || foe.type.id != type)
            throw new AssertionError(name + " missing native body");
        boolean live = mode == 2 || mode == 3;
        if ((foe.health > 0) != live) throw new AssertionError(name + " wrong health");
        if (live) foe.killed();
        if (!foe.isAdded() || foe.dead != live) throw new AssertionError(name + " wrong death flag");
        CommandAI ai = unit.command();
        boolean queue = mode % 2 != 0;
        if (mode < 4) {
            var commander = Player.create();
            commander.team(Team.sharded);
            commander.name = name;
            int[] ids = {actor};
            if (queue)
                InputHandler.commandUnits(commander, ids, null, null, new Vec2(70,260), false, true);
            InputHandler.commandUnits(commander, ids, null, foe, new Vec2(212,210), queue, true);
        }
        for (int tick = 0; tick <= 4; tick++) {
            context = name + " tick=" + tick;
            if (tick == 2) {
                foe.x += 8;
                foe.vel.set(-0.5f, 0.75f);
                foe.shield = 4.25f;
                if (queue) finish.invoke(ai);
            }
            if (tick == 3) foe.remove();
            Vars.state.updateId++;
            Time.delta = 1f;
            Time.time = 1000f + tick;
            Vars.state.teams.updateTeamStats();
            if (tick > 0) unit.update();
            check(in, ai);
            logic.sample(in, context);
        }
        cases++;
    }

    void run(Path dir) throws Exception {
        finish = CommandAI.class.getDeclaredMethod("finishPath");
        finish.setAccessible(true);
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(
                dir.resolve("flight-targets.bin"))))) {
            logic = new CheckFallingLogic(in.readUTF());
            while (in.available() > 0) scenario(in, dir);
            logic.finish();
        }
        System.out.println("Descending targets cases=" + cases + " samples=" + samples
            + " active=" + active + " queued=" + queued + " scans=" + found + " differences=" + differences);
        if (cases != 160 || samples != 800 || active != 216 || queued != 100 ||
                found != 612 || differences != 0)
            throw new AssertionError("falling target mismatch");
    }

    public static void main(String[] args) throws Exception {
        var dir = Path.of(args[0]);
        mindustry.core.Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods = new mindustry.mod.Mods();
        Vars.collisions = new EntityCollisions();
        new CheckFallingTargets().run(dir);
    }
}
