import arc.Core;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.io.TypeIO;
import mindustry.logic.*;

/** Compare the live BuilderComp queue after each assembled instruction,
 * including a break immediately after a rejected or off-map placement. */
public final class CheckLogicPlans {
    static int errors, scenarios, records, queued, removals, references;

    static void run(DataInputStream in) throws IOException {
        Groups.clear();
        Vars.state = new GameState();
        var kind = Vars.content.unit(in.readShort());
        var team = Team.get(in.readUnsignedByte());
        boolean privileged = in.readBoolean();
        var rules = Vars.state.rules;
        rules.editor = in.readBoolean();
        rules.sector = in.readBoolean() ? CheckCampaign.sector("serpulo-170") : null;
        boolean research = in.readBoolean();
        rules.logicUnitBuild = in.readBoolean();
        rules.logicUnitDeconstruct = in.readBoolean();
        rules.pvp = in.readBoolean();
        rules.waves = false;
        rules.logicUnitControl = true;
        rules.unitCap = 1000;
        for (var b : new mindustry.world.Block[]{Blocks.conveyor, Blocks.sorter, Blocks.copperWall}) {
            if (research) b.quietUnlock();
            else b.clearUnlock();
        }
        String source = in.readUTF();
        var tile = Vars.world.tile(10, 10);
        tile.setBlock(Blocks.air);
        tile.setBlock(Blocks.microProcessor, team, 0);
        Vars.world.tile(18, 16).setBlock(Blocks.copperWall, team, 0);
        Unit unit = kind.create(team);
        unit.set(120, 120);
        unit.add();
        Vars.state.teams.updateTeamStats();
        var exec = new LExecutor();
        exec.privileged = privileged;
        exec.team = team;
        var asm = LAssembler.assemble(source, privileged);
        asm.getVar("@this").setconst(tile.build);
        exec.load(asm);
        for (String line : source.split("\n")) {
            exec.runOnce();
            boolean exists = in.readBoolean();
            var plan = unit.plans.isEmpty() ? null : unit.plans.first();
            boolean match = exists == (plan != null) && unit.plans.size <= 1;
            String expected = "empty";
            if (exists) {
                int pos = in.readInt(), block = in.readShort(), rotation = in.readUnsignedByte();
                boolean breaking = in.readBoolean();
                byte[] config = in.readNBytes(in.readInt());
                expected = pos + "/" + block + "/" + rotation + "/" + breaking + Arrays.toString(config);
                if (plan != null) {
                    var buf = new ByteArrayOutputStream();
                    TypeIO.writeObject(new Writes(new DataOutputStream(buf)), plan.config);
                    match &= pos == plan.tile().pos() && block == (plan.block == null ? 0 : plan.block.id)
                        && rotation == plan.rotation && breaking == plan.breaking
                        && Arrays.equals(config, buf.toByteArray());
                }
            }
            if (!match && errors++ < 12)
                System.err.println("case=" + scenarios + " " + kind + " after " + line + " Rust="
                    + expected + " JAR=" + (plan == null ? "empty" : plan.tile().pos() + "/"
                    + plan.block + "/" + plan.rotation + "/" + plan.breaking + " " + plan.config));
            if (plan != null) {
                queued++;
                if (plan.breaking) removals++;
                if (plan.config instanceof Building) references++;
            }
            records++;
        }
        scenarios++;
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        Core.files = new arc.mock.MockFiles();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        Vars.world.resize(144, 144).fill();
        Vars.world.beginMapLoad();
        Groups.resize(-200, -200, 1552, 1552);
        try (var in = new DataInputStream(new BufferedInputStream(
                Files.newInputStream(Path.of(args[0], "logic-orders.bin"))))) {
            while (in.available() > 0) run(in);
        }
        if (errors > 0) throw new AssertionError(errors + " divergent build orders in " + records);
        System.out.println("OK logic orders build=" + Version.buildString() + " scenarios=" + scenarios
            + " steps=" + records + " queued=" + queued + " breaks=" + removals + " references=" + references);
    }
}
