import arc.Core;
import arc.mock.MockFiles;
import java.io.DataInputStream;
import java.io.IOException;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.game.Team;
import mindustry.gen.Unit;
import mindustry.logic.*;
import mindustry.type.Item;
import mindustry.type.UnitType;

/** Run the real world-processor instructions on a fresh radar interval.
 * Preserve the type of each result, including a null versus numeric zero. */
final class CheckFallingLogic {
    final String source;
    final String[] lines;
    final int[] errors;
    int readings, fetched, detected, dead, differences;

    CheckFallingLogic(String source) {
        Core.files = new MockFiles();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        this.source = source;
        lines = source.split("\n");
        errors = new int[lines.length];
    }

    void sample(DataInputStream in, String where) throws IOException {
        var exec = new LExecutor();
        exec.team = Team.sharded;
        exec.privileged = true;
        exec.load(LAssembler.assemble(source, true));
        var site = Vars.world.tile(17,14).build;
        if (site == null || site.block != mindustry.content.Blocks.duo || exec.instructions.length != lines.length)
            throw new AssertionError(where + " invalid radar source or program");
        exec.optionalVar("site").setobj(site);
        for (int i = 0; i < lines.length; i++) {
            exec.runOnce();
            var out = exec.optionalVar(i == 0 ? "found" : "out" + i);
            int kind;
            double value;
            if (!out.isobj) { kind = 1; value = out.numval; }
            else if (out.objval == null) { kind = 0; value = 0; }
            else if (out.objval instanceof Unit u) { kind = 2; value = u.id; }
            else if (out.objval instanceof UnitType t) { kind = 3; value = t.id; }
            else if (out.objval instanceof Item item) { kind = 4; value = item.id; }
            else throw new AssertionError(where + " " + lines[i] + " unexpected " + out.objval);

            if (kind == 2 && i == 0) fetched++;
            if (kind == 2 && lines[i].startsWith("radar ")) detected++;
            if (value == 1 && lines[i].endsWith(" @dead") && exec.optionalVar("found").obj() != null) dead++;
            int rustKind = in.readUnsignedByte();
            double rustValue = in.readDouble();
            if (rustKind != kind || rustValue != value) {
                if (++errors[i] <= 2)
                    System.err.println(where + " " + lines[i] + " Rust=" + rustKind + "/" + rustValue
                        + " JAR=" + kind + "/" + value);
                differences++;
            }
            readings++;
        }
    }

    void finish() {
        System.out.println("Falling sensors readings=" + readings + " seen=" + fetched + " detected=" + detected
            + " dead=" + dead + " differences=" + differences);
        if (readings != 31200 || fetched != 480 || detected != 1224 || dead != 120 || differences != 0) {
            System.err.println("sensor errors=" + Arrays.toString(errors));
            throw new AssertionError("falling processor mismatch");
        }
    }
}
