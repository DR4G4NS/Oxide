import arc.util.Interval;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.BuildPayload;

/** Observe the controller's own search timer and the targets of each
 * mount through changes in cargo, team and body identity. */
final class CheckReacquire {
    private static int key(Object target) {
        return target == null ? -1 : ((Entityc)target).id();
    }

    static void run(String dir) throws Exception {
        var target = AIController.class.getDeclaredField("target");
        var timer = AIController.class.getDeclaredField("timer");
        target.setAccessible(true);
        timer.setAccessible(true);
        var errors = new TreeMap<String, Integer>();
        int ticks = 0, locks = 0, scans = 0, mounts = 0, turns = 0, triggers = 0;
        var file = Path.of(dir, "reacquire-" + Version.buildString() + ".bin");
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))) {
            int previousFloor = -1;
            for (int scene = 0; scene < 768; scene++) {
                int kind = in.readShort(), id = in.readInt(), floor = in.readShort();
                int builder = in.readShort(), mode = in.readUnsignedByte();
                boolean wave = mode >= 8 && mode < 16;
                boolean explicit = mode >= 16;
                Team team = wave ? Team.crux : Team.sharded, other = wave ? Team.sharded : Team.crux;
                int[] weapons = new int[in.readUnsignedShort()];
                for (int i = 0; i < weapons.length; i++) weapons[i] = in.readUnsignedByte();
                Groups.clear();
                Vars.state = new GameState();
                Vars.state.rules.unitCap = 1000;
                Vars.state.rules.waves = wave;
                Vars.indexer = new BlockIndexer();
                Vars.controlPath = new ControlPathfinder();
                if (floor != previousFloor) {
                    for (int y = 0; y < 112; y++) for (int x = 0; x < 112; x++)
                        Vars.world.tiles.set(x, y, new Tile(x, y, floor, 0, 0));
                    previousFloor = floor;
                }
                Time.clear();
                Time.setInternalTime(0);
                Time.time = 0;
                Time.delta = 1;
                var unit = Vars.content.unit(kind).create(team);
                unit.set(248, 425);
                unit.id = id;
                unit.rotation = 137;
                unit.add();
                unit.updateLastPosition();
                var ai = (AIController)unit.controller();
                if (wave) {
                    for (var m : unit.mounts) m.reload = 1_000_000;
                } else {
                    unit.command().command(UnitCommand.moveCommand);
                    unit.command().setStance(UnitStance.holdFire);
                }
                Unit foe = null, second = null;
                var cargo = new BuildPayload(Vars.content.block(216), other);
                Time.setInternalTime(1000);
                Time.time = 1000;
                for (int step = 1; step <= (wave ? 128 : 66); step++) {
                    int victim = in.readInt();
                    boolean loaded = in.readBoolean(), friend = in.readBoolean();
                    Time.delta = in.readFloat();
                    if (mode >= 24) {
                        int extra = in.readInt();
                        if (extra != -1 && second == null) {
                            second = Vars.content.unit(15).create(other);
                            second.set(277, 420);
                            second.id = extra;
                            second.add();
                            second.updateLastPosition();
                        }
                    }
                    if (foe == null || foe.id != victim) {
                        if (foe != null) foe.remove();
                        foe = Vars.content.unit(builder).create(other);
                        foe.set(291, 418);
                        foe.id = victim;
                        foe.add();
                        foe.updateLastPosition();
                    }
                    foe.team(friend ? team : other);
                    var hold = (Payloadc)foe;
                    hold.payloads().clear();
                    if (loaded) hold.addPayload(cargo);
                    if (explicit && step == 1) unit.command().commandTarget(foe);
                    Time.update();
                    Vars.state.updateId++;
                    Groups.unit.updatePhysics();
                    Vars.state.teams.updateTeamStats();
                    if (wave) {
                        unit.set(248, 425);
                        unit.vel.setZero();
                        unit.rotation = 137;
                        unit.updateLastPosition();
                        ai.updateWeapons();
                    } else {
                        unit.update();
                    }
                    int order = explicit ? in.readInt() : -1;
                    int main = key(target.get(ai)), expected = in.readInt();
                    float last = ((Interval)timer.get(ai)).getTimes()[0], clock = in.readFloat();
                    String mismatch = "";
                    if (explicit && order != key(unit.command().attackTarget))
                        mismatch += " order=" + order + "/" + key(unit.command().attackTarget);
                    if (main != expected) mismatch += " main=" + expected + "/" + main;
                    if (last != clock) mismatch += " last=" + clock + "/" + last;
                    ticks++;
                    if (main != -1) locks++;
                    if (last == Time.time) scans++;
                    for (int index : weapons) {
                        var m = unit.mounts[index];
                        int aim = in.readInt();
                        boolean rotate = in.readBoolean(), shoot = in.readBoolean();
                        if (key(m.target) != aim || rotate != m.rotate || shoot != m.shoot)
                            mismatch += " mount=" + index + " target=" + aim + "/" + key(m.target)
                                + " rotating=" + rotate + "/" + m.rotate + " firing=" + shoot + "/" + m.shoot;
                        if (m.target != null) mounts++;
                        if (m.rotate) turns++;
                        if (m.shoot) triggers++;
                    }
                    if (!mismatch.isEmpty()) {
                        String key = kind + "/" + mode;
                        if (errors.merge(key, 1, Integer::sum) == 1)
                            System.err.println("search " + key + " builder=" + builder + " step=" + step + mismatch);
                    }
                }
            }
            if (in.read() != -1) throw new AssertionError("extra command search bytes");
        }
        Groups.clear();
        String summary = " ticks=" + ticks + " locks=" + locks + " scans=" + scans
            + " mounts=" + mounts + " turns=" + turns + " triggers=" + triggers;
        if (!errors.isEmpty() || ticks != 62592 || locks != 26970 || scans != 2928
                || mounts != 48600 || turns != 47158 || triggers != 19089)
            throw new AssertionError(summary + " " + errors);
        System.out.println("OK command searches" + summary);
    }
}
