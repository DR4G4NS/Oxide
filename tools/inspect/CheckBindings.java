import arc.Core;
import arc.util.Time;
import java.util.Arrays;
import mindustry.content.*;
import mindustry.type.Item;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;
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

    static int reloads, links, turns, resets;

    static void reconfigure(DataInputStream in) throws IOException {
        Groups.clear();
        Vars.state = new GameState();
        Vars.state.rules.unitCap = 1000;
        Vars.state.rules.allowEditWorldProcessors = true;
        for (int id = 101; id <= 107; id++) {
            var unit = UnitTypes.dagger.create(Team.sharded);
            unit.id = id;
            unit.set(80, 80);
            unit.add();
        }
        Vars.state.teams.updateTeamStats();
        var block = Vars.content.block(in.readShort());
        var processor = Vars.world.tile(10, 10);
        var target = Vars.world.tile(14, 14);
        target.setBlock(Blocks.air);
        target.setBlock(Blocks.memoryCell, Team.sharded, 0);
        for (int i = 0; i < 480; i++) {
            if (in.readBoolean()) {
                processor.setBlock(Blocks.air);
                processor.setBlock(block, Team.sharded, 0);
                resets++;
            }
            var build = (LogicBuild) processor.build;
            int size = in.readInt();
            if (size > 0) {
                build.configured(null, in.readNBytes(size));
                reloads++;
            } else if (size == -1) {
                build.configured(null, target.pos());
                links++;
            }
            Time.time = i;
            if (block.id == 434 && i % 100 == 0) build.liquids.set(Liquids.cryofluid, 7.02f);
            build.updateConsumption();
            build.updateTile();
            var exec = build.executor;
            var link = exec.optionalVar("cell1");
            var copy = exec.optionalVar("copy");
            int[] got = {
                (int)exec.counter.numval,
                exec.binds == null ? 0 : exec.binds[0],
                exec.unit.obj() instanceof Unit u ? u.id : -1,
                copy.obj() instanceof Unit held ? held.id : -1,
                exec.textBuffer.length(),
                (int)exec.optionalVar("calls").num(),
                (int)exec.optionalVar("n").num(),
                exec.links.length,
                link.constant ? 1 : 0,
                link.obj() instanceof Building b ? b.pos() : link.obj() instanceof Item type ? type.id :
                    link.obj() == null ? -1 : -2
            };
            int[] wanted = new int[got.length];
            for (int j = 0; j < wanted.length; j++) wanted[j] = in.readInt();
            if (!Arrays.equals(got, wanted) && errors++ < 12)
                System.err.println(block + " tick=" + i + " Rust=" + Arrays.toString(wanted)
                    + " JAR=" + Arrays.toString(got));
            turns++;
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
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0], "binding-edits.bin"))))) {
            while (in.available() > 0) reconfigure(in);
        }
        if (errors != 0) throw new AssertionError(errors + " divergent bindings in " + checked);
        System.out.println("OK unit bindings build=" + Version.buildString() + " steps=" + checked
            + " selected=" + selected + " disabled=" + disabled + " edits=" + edits
            + " ticks=" + turns + " reloads=" + reloads + " links=" + links + " buildings=" + resets);
    }
}
