import arc.Core;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.UnitTypes;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;

/** Exercise team cache membership separately from live unit ownership. */
public final class CheckLogicRoster {
    static int ticks, instructions, downed, pilots, errors;

    static void change(DataInputStream in) throws IOException {
        int op = in.readUnsignedByte(), id = in.readInt(), kind = in.readShort();
        var team = Team.get(in.readUnsignedByte());
        switch (op) {
            case 1, 2 -> {
                var unit = (op == 2 ? UnitTypes.alpha : Vars.content.unit(kind)).create(team);
                unit.id = id;
                unit.set(80, 80);
                unit.add();
                if (op == 2) {
                    var player = Player.create();
                    player.id = kind;
                    player.team(team);
                    player.add();
                    player.unit(unit);
                    pilots++;
                }
            }
            case 3 -> Groups.unit.getByID(id).remove();
            case 4 -> Groups.unit.getByID(id).killed();
            case 5 -> {
                Groups.player.getByID(kind).remove();
                var old = Groups.unit.getByID(id);
                if (old != null) old.remove();
            }
            default -> throw new IOException("unknown roster action " + op);
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        Core.files = new arc.mock.MockFiles();
        Core.audio = new arc.mock.MockAudio();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        Groups.resize(-200, -200, 700, 700);
        try (var in = new DataInputStream(new BufferedInputStream(
                Files.newInputStream(Path.of(args[0], "logic-roster.bin"))))) {
            String source = in.readUTF();
            var exec = new LExecutor();
            exec.team = Team.sharded;
            exec.privileged = true;
            exec.load(LAssembler.assemble(source, true));
            while (in.available() > 0) {
                boolean before = in.readBoolean();
                Vars.state.teams.updateTeamStats();
                int n = in.readUnsignedByte();
                if (before && n != 0) throw new IOException("unexpected group edit");
                for (int i = 0; i < n; i++) change(in);
                for (String line : source.split("\n")) {
                    exec.runOnce();
                    int total = in.readInt(), result = in.readInt(), selected = in.readInt();
                    int count = (int) exec.optionalVar("count").num();
                    int got = exec.optionalVar("got").obj() instanceof Unit u ? u.id : -1;
                    int bound = exec.unit.obj() instanceof Unit u ? u.id : -1;
                    if (exec.unit.obj() instanceof Unit u && u.dead && u.isAdded()) downed++;
                    if ((total != count || result != got || selected != bound) && errors++ < 12)
                        System.err.println("tick " + ticks + " " + line + " Rust=" + total + "/" + result
                            + "/" + selected + " JAR=" + count + "/" + got + "/" + bound);
                    instructions++;
                }
                ticks++;
            }
        }
        if (errors != 0) throw new AssertionError(errors + " roster differences");
        System.out.println("OK logic roster build=" + Version.buildString() + " ticks=" + ticks
            + " instructions=" + instructions + " pilots=" + pilots + " downed=" + downed);
    }
}
