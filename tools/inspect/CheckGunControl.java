import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.blocks.defense.turrets.*;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;
import mindustry.world.blocks.payloads.BuildPayload;

/** Execute ControlI at the documented point between building turns.
 * Read the three sensors both at the command and after the turret update. */
final class CheckGunControl {
    private final Map<String, Integer> differences = new TreeMap<>();
    private int block, ammo, mode, tick;
    private int cases, turns, instructions, possessed, controlled, locks, firing, shots;
    private DataInputStream in;

    private void compare(String key, float expected, float value) {
        if (Math.abs(expected - value) <= 0.0006f) return;
        String kind = mode + "/" + key;
        if (differences.merge(kind, 1, Integer::sum) == 1)
            System.err.println("control " + kind + " " + block + "/" + ammo + " t=" + tick
                + " Rust=" + expected + " JAR=" + value);
    }

    private void sensors(String pass, TurretBuild gun) throws IOException {
        compare(pass + " x", in.readFloat(), (float)gun.sense(LAccess.shootX));
        compare(pass + " y", in.readFloat(), (float)gun.sense(LAccess.shootY));
        compare(pass + " fire", in.readFloat(), (float)gun.sense(LAccess.shooting));
        compare(pass + " timer", in.readFloat(), Math.max(gun.logicControlTime, 0f));
    }

    private void command(TurretBuild gun, Unit foe, Building wall) throws IOException {
        int action = in.readUnsignedByte();
        if (action == 0) return;
        var x = CheckLogicControl.num(in.readFloat());
        var y = CheckLogicControl.num(in.readFloat());
        var shoot = CheckLogicControl.num(in.readFloat());
        var zero = CheckLogicControl.num(0);
        var executor = new LExecutor();
        executor.team = Team.sharded;
        executor.privileged = action < 7 || action == 8;
        mindustry.world.Tile processor = null;
        if (action >= 9) {
            processor = action == 11 ? Vars.world.tile(36,36) : Vars.world.tile(16,22);
            processor.setBlock(mindustry.content.Blocks.microProcessor, action == 10 ? Team.crux : Team.sharded, 0);
            executor.build = (mindustry.world.blocks.logic.LogicBlock.LogicBuild)processor.build;
            executor.team = processor.team();
        }
        var target = CheckLogicControl.obj(gun);
        if (action == 1 || action == 7 || action >= 9) {
            new LExecutor.ControlI(LAccess.shoot, target, x, y, shoot, zero).run(executor);
        } else {
            var value = switch (action) {
                case 2 -> CheckLogicControl.obj(foe);
                case 3 -> CheckLogicControl.obj(wall);
                case 4 -> CheckLogicControl.obj(null);
                case 5 -> CheckLogicControl.num(21);
                case 6 -> CheckLogicControl.obj(Vars.content.item(1));
                case 8 -> {
                    var projectile = Bullet.create();
                    projectile.set(210, 98);
                    projectile.deltaX = 0.3f;
                    projectile.deltaY = -0.48f;
                    yield CheckLogicControl.obj(projectile);
                }
                default -> throw new AssertionError("action " + action);
            };
            new LExecutor.ControlI(LAccess.shootp, target, value, shoot, zero, zero).run(executor);
        }
        if (processor != null) processor.setAir();
        instructions++;
        sensors("now", gun);
    }

    private void runCase() throws Exception {
        block = in.readShort();
        int item = in.readShort(), liquid = in.readShort();
        ammo = in.readShort();
        int fuel = in.readShort();
        mode = in.readShort();
        Vars.state = new GameState();
        Vars.state.rules.unitCap = 1000;
        var tile = Vars.world.tile(16,16);
        var type = (Turret)Vars.content.block(block);
        tile.setBlock(type, Team.sharded, 0);
        var gun = (TurretBuild)tile.build;
        gun.placed();
        gun.health = 320;
        var wall = Vars.world.tile(26,21);
        wall.setBlock(Vars.content.block(216), Team.sharded, 0);
        var foe = Vars.content.unit(58).create(Team.crux);
        foe.set(gun.x + 46, gun.y + 12);
        foe.id = 43;
        foe.add();
        foe.updateLastPosition();
        foe.health = 100000;
        var payloads = (Payloadc)foe;
        var cargo = new BuildPayload(Vars.content.block(216), Team.crux);
        var pilot = Player.create();
        pilot.team(Team.sharded);
        boolean held = false;
        Time.clear();
        Time.time = 240;
        Time.setInternalTime(240);
        Mathf.rand.setSeed(1111);
        for (tick = 1; tick <= 232; tick++) {
            Time.delta = in.readFloat();
            Time.update();
            foe.set(in.readFloat(), in.readFloat());
            payloads.payloads().clear();
            if (in.readBoolean()) payloads.addPayload(cargo);
            boolean active = in.readBoolean();
            if (held != active) {
                pilot.unit(active ? gun.unit() : null);
                held = active;
            }
            if (active) {
                gun.unit().aimX(gun.x - 78);
                gun.unit().aimY(gun.y + 54);
                gun.unit().isShooting(true);
                possessed++;
            }
            if (gun.controlled() != active) throw new AssertionError("turret owner " + tick);
            if (gun.power != null) gun.power.status = 1;
            if (in.readBoolean()) {
                if (item >= 0) {
                    var it = Vars.content.item(item);
                    while (gun.acceptItem(gun,it)) gun.handleItem(gun,it);
                }
                CheckTurretHits.refill(gun, liquid);
                CheckTurretHits.refill(gun, fuel);
                if (type instanceof LaserTurret) CheckTurretHits.refill(gun, 3);
                gun.heatReq = Math.max(type.heatRequirement, 0);
            }
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            command(gun, foe, wall.build);
            gun.updateConsumption();
            gun.updateTile();
            sensors("updated", gun);
            compare("lock", in.readBoolean() ? 1 : 0, gun.target != null ? 1 : 0);
            float hold = in.readFloat(), actual = Math.max(0f, gun.warmupHold);
            if (hold != actual) compare("hold", 0, 1);
            compare("rotation", in.readFloat(), gun.rotation);
            compare("warmup", in.readFloat(), gun.shootWarmup);
            compare("charge", in.readFloat(), gun.charge);
            compare("reload", in.readFloat(), gun.reloadCounter);
            compare("shots", in.readInt(), gun.totalShots);
            turns++;
            if (gun.logicControlled()) controlled++;
            if (gun.target != null) locks++;
            if (gun.isShooting) firing++;
        }
        shots += gun.totalShots;
        cases++;
        CheckTurretFire.clear();
        tile.setAir();
        wall.setAir();
    }

    void run(String folder) throws Exception {
        Vars.world.resize(40, 40).fill();
        var path = Path.of(folder, "turret-control-" + Version.buildString() + ".bin");
        try (var stream = new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))) {
            in = stream;
            for (int i = 0; i < 192; i++) runCase();
            if (in.read() != -1) throw new AssertionError("trailing control data");
        }
        String summary = " cases=" + cases + " turns=" + turns + " instructions=" + instructions
            + " player=" + possessed + " logic=" + controlled + " locks=" + locks
            + " firing=" + firing + " shots=" + shots;
        if (!differences.isEmpty() || turns != 44544 || instructions != 1280 || possessed != 1792
                || controlled != 30848 || locks != 22788 || firing != 28001 || shots != 4047)
            throw new AssertionError(summary + " " + differences);
        System.out.println("OK turret controls" + summary);
    }
}
