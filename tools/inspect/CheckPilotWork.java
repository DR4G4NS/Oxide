import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.entities.units.BuildPlan;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.ConstructBlock;

/** Follow a pilot's last construction queue on the detached hull. */
final class CheckPilotWork {
    private final Map<String, Integer> errors = new TreeMap<>();
    private int cases, samples, plans, breaking, loaded, paused, done, differences;
    private String where;
    private int mode;

    private void compare(String field, double rust, double jar) {
        if (rust == jar) return;
        String key = mode + "/" + field;
        if (errors.merge(key, 1, Integer::sum) < 3)
            System.err.println(where + " " + field + " Oxide=" + rust + " JAR=" + jar);
        differences++;
    }

    private void flight(DataInputStream in, Path dir) throws Exception {
        int kind = in.readShort();
        mode = in.readUnsignedByte();
        int id = in.readInt();
        Time.clear();
        Time.time = 0;
        Time.delta = 1;
        CheckWorldSave.load(dir.resolve(mode % 3 == 1 ? "pilot-work-1.msav" : "pilot-work-0.msav"));
        var core = Vars.world.build(15, 20);
        var site = Vars.world.tile(20, 20);
        if (core == null || core.items.get(Items.copper) != 120) throw new AssertionError("inventory");
        Player p = Player.create();
        p.id = 71;
        p.team(Team.sharded);
        p.con = new CheckPlayerMotion.Local();
        p.con.player = p;
        p.add();
        Unit u = Vars.content.unit(kind).create(Team.sharded);
        u.id = id;
        u.spawnedByCore = mode < 6;
        u.set(80, 160);
        u.rotation = 90;
        u.health = 100;
        if (mode < 6) {
            if (mode >= 3) p.lastCommand = mindustry.ai.UnitCommand.moveCommand;
            u.controller(p);
            u.add();
        } else {
            u.add();
            p.unit(u);
            if (mode >= 9) p.lastCommand = null;
        }
        u.snapSync();
        u.updateLastPosition();
        u.aim(80, 232);
        u.controlWeapons(false, false);
        u.stack.set(Items.lead, 3);
        Vars.state.teams.updateTeamStats();
        if (mode % 3 == 0) {
            Time.delta = 6.625f;
            u.updateBuildLogic();
        }
        u.addBuild(mode % 3 == 1 ? new BuildPlan(20, 20) : new BuildPlan(20, 20, 0, Blocks.copperWall));
        u.updateBuilding = mode % 3 != 2;
        if (mode % 3 == 1) {
            Time.delta = 4.625f;
            u.updateBuildLogic();
        }
        Time.delta = 1;
        if (mode < 6) u.damagePierce(100f);
        else u.kill();
        if (!u.dead || !p.dead() || !u.isAdded()) throw new AssertionError("death " + kind);
        p.update();
        arc.math.Mathf.rand.setSeed(7325 + cases);
        for (int t = 0; t <= 56; t++) {
            where = kind + "/" + mode + " t=" + t;
            if (t == 8) p.remove();
            if (t > 0) {
                Time.delta = t == 1 ? 0.375f : t == 2 ? 1.625f : 1;
                Time.update();
                Vars.state.updateId++;
                Vars.state.teams.updateTeamStats();
                u.update();
            }
            if (u.isAdded() != (t < 56)) throw new AssertionError("landing at " + where);
            if (u.isAdded()) {
                compare("item", in.readShort(), u.stack.item.id);
                compare("amount", in.readInt(), u.stack.amount);
                compare("enabled", in.readBoolean() ? 1 : 0, u.updateBuilding ? 1 : 0);
                var plan = u.buildPlan();
                compare("plan", in.readInt(), plan == null ? -1 : plan.tile().pos());
                compare("break", in.readBoolean() ? 1 : 0, plan != null && plan.breaking ? 1 : 0);
                compare("elevation", in.readFloat(), u.elevation);
                if (plan != null) plans++;
                if (plan != null && plan.breaking) breaking++;
                if (!u.updateBuilding) paused++;
                if (u.stack.amount == 3) loaded++;
            }
            CheckFallingSave.context = where;
            CheckFallingSave.sync(in, true, true);
            compare("copper", in.readInt(), core.items.get(Items.copper));
            compare("site", in.readShort(), site.blockID());
            compare("progress", in.readFloat(),
                site.build instanceof ConstructBlock.ConstructBuild b ? b.progress : 0);
            if (t == 56 && (mode % 3 == 1 ? site.block() == Blocks.air : site.block() == Blocks.copperWall)) done++;
            samples++;
        }
        cases++;
    }

    private void run(Path dir) throws Exception {
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("pilot-work.bin"))))) {
            while (in.available() > 0) flight(in, dir);
        }
        String summary = "pilot work cases=" + cases + " samples=" + samples + " plans=" + plans
            + " breaking=" + breaking + " paused=" + paused + " loaded=" + loaded + " done=" + done
            + " syncs=" + CheckFallingSave.replicated;
        if (cases != 96 || samples != 5472 || plans != 1832 || breaking != 324 ||
                paused != 1792 || loaded != 5376 || done != 44 || CheckFallingSave.replicated != 5376 ||
                differences != 0)
            throw new AssertionError(summary + " differences=" + differences + " " + errors);
        System.out.println("OK " + summary);
    }

    public static void main(String[] args) throws Exception {
        var dir = Path.of(args[0]);
        mindustry.core.Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods = new mindustry.mod.Mods();
        Vars.collisions = new mindustry.entities.EntityCollisions();
        Vars.fogControl = new mindustry.game.FogControl();
        Vars.netServer = new mindustry.core.NetServer();
        new CheckPilotWork().run(dir);
    }
}
