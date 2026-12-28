import arc.Core;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;

/** Run assembled ubind operands through the executor with changing team caches. */
public final class CheckBindings {
    static int checked, selected, disabled, edits, errors;

    static void run(DataInputStream in, String source) throws IOException {
        Groups.clear();
        Vars.state = new GameState();
        Vars.state.rules.unitCap = 1000;
        var exec = new LExecutor();
        exec.privileged = in.readBoolean();
        exec.team = Team.sharded;
        exec.load(LAssembler.assemble(source, exec.privileged));
        int steps = in.readInt();
        for (int step = 0; step < steps; step++) {
            boolean enabled = in.readBoolean();
            Vars.state.rules.logicUnitControl = enabled;
            if (!enabled && !exec.privileged) disabled++;
            int change = in.readUnsignedByte();
            for (int j = 0; j < change; j++) {
                int id = in.readInt(), kind = in.readShort();
                Team team = Team.get(in.readUnsignedByte());
                if (kind < 0) {
                    Groups.unit.getByID(id).remove();
                } else {
                    var unit = Vars.content.unit(kind).create(team);
                    unit.id = id;
                    unit.set(80, 80);
                    unit.add();
                }
                edits++;
            }
            Vars.state.teams.updateTeamStats();
            exec.runOnce();
            boolean object = in.readBoolean();
            int wanted = in.readInt(), dagger = in.readInt(), nova = in.readInt();
            int id = exec.unit.obj() instanceof Unit u ? u.id : -1;
            int a = exec.binds == null ? 0 : exec.binds[0];
            int b = exec.binds == null ? 0 : exec.binds[5];
            if (exec.unit.isobj != object || id != wanted || a != dagger || b != nova) {
                if (errors++ < 12)
                    System.err.println("instruction " + step + " privileged=" + exec.privileged
                        + " enabled=" + enabled + " Rust=" + wanted + "," + dagger + "," + nova
                        + " JAR=" + id + "," + a + "," + b);
            }
            if (id >= 0) selected++;
            checked++;
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        Core.files = new arc.mock.MockFiles();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        Groups.resize(-250, -250, 756, 756);
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0], "bindings.bin"))))) {
            var source = new String(in.readNBytes(in.readInt()), StandardCharsets.UTF_8);
            while (in.available() > 0) run(in, source);
        }
        if (errors != 0) throw new AssertionError(errors + " divergent bindings in " + checked);
        System.out.println("OK unit bindings build=" + Version.buildString() + " steps=" + checked
            + " selected=" + selected + " disabled=" + disabled + " edits=" + edits);
    }
}
