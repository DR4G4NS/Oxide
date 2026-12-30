import arc.math.geom.Vec2;
import arc.net.Client;
import arc.util.io.Reads;
import java.io.ByteArrayInputStream;
import java.io.DataInputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.concurrent.TimeUnit;
import java.util.function.BooleanSupplier;
import mindustry.Vars;
import mindustry.ai.UnitStance;
import mindustry.ai.types.CommandAI;
import mindustry.content.Blocks;
import mindustry.content.UnitTypes;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;

/** Observe the same CommandAI on both sides of a PvP match. Neither client
 * simulates the controller. Only movement of the target comes from input. */
final class SmokeOrders implements SmokeJoin1597.OrderProbe {
    final Path folder;
    private final String core;
    private final boolean cargo;
    private int loaded, unladen, dropped;
    private int pointAims, objectAims, reusedAims;
    private boolean armed;
    private int attempts, retained;
    private Unit pilot;
    private int team, actor, target, followed, moved, cleared, blocks;
    private float first = Float.NaN, elapsed, origin;
    private String last = "waiting for both ships";
    private Throwable failure;

    SmokeOrders(String[] args) {
        folder = Path.of(args[2]);
        core = args.length > 3 ? args[3] : "shard";
        cargo = !core.equals("shard");
    }

    private void meet(String stage) throws Exception {
        Files.createFile(folder.resolve(stage + "-" + team));
        SmokeJoin1597.awaitGate(folder.resolve(stage + "-" + (team == 1 ? 5 : 1)).toString());
    }

    private synchronized void until(String stage, BooleanSupplier done) throws Exception {
        long end = System.nanoTime() + TimeUnit.SECONDS.toNanos(18);
        while (failure == null && !done.getAsBoolean() && System.nanoTime() < end) wait(100);
        if (failure != null || !done.getAsBoolean())
            throw new AssertionError("orders " + stage + " team=" + team + " " + last
                + " ticks=" + elapsed + " blocks=" + blocks, failure);
    }

    public synchronized boolean packet(Object packet) {
        try {
            if (packet instanceof StateSnapshotCallPacket state) {
                state.handled();
                if (followed >= 3) {
                    if (Float.isNaN(first)) first = state.waveTime;
                    elapsed = first - state.waveTime;
                }
            } else if (cargo && packet instanceof PayloadDroppedCallPacket drop) {
                drop.handled();
                int expected = switch (attempts) {
                    case 0 -> 79;
                    case 1 -> 83;
                    case 2 -> 84;
                    default -> throw new AssertionError("duplicate payload drop");
                };
                if (drop.x != expected * 8f || drop.y != 800f)
                    throw new AssertionError("wrong drop at " + drop.x + "," + drop.y);
                attempts++;
                retained = 0;
            } else if (packet instanceof BlockSnapshotCallPacket frame) {
                frame.handled();
                var in = new DataInputStream(new ByteArrayInputStream(frame.data));
                for (int i = 0; i < frame.amount; i++) {
                    int pos = in.readInt();
                    var block = Vars.content.block(in.readShort());
                    var build = block.newBuilding().create(block, Team.sharded);
                    in.mark(in.available());
                    build.readSync(Reads.get(in), build.version());
                    if (pos == ((45 << 16) | 100) && followed >= 3) {
                        if (block != Blocks.duo) throw new AssertionError("wrong sync site");
                        blocks++;
                    }
                    int column = pos >> 16;
                    if (followed >= 3 && (pos & 0xffff) == 54 &&
                        (column == 120 || column == 134 || column == 140)) {
                        if (block != Blocks.duo) throw new AssertionError("wrong processor target");
                        // readSync intentionally keeps the local rotation. Read the
                        // exact same bytes as a full building to check the wire angle.
                        if (((TurretBuild)build).rotation != 90f)
                            throw new AssertionError("client prediction was overwritten");
                        int left = in.available();
                        in.reset();
                        var gun = (TurretBuild)block.newBuilding().create(block, Team.sharded);
                        gun.readAll(Reads.get(in), gun.version());
                        if (in.available() != left) throw new AssertionError("wrong gun record length");
                        float expected = column == 120 ? 45f : column == 134 ? 180f : 270f;
                        if (!arc.math.Angles.within(gun.rotation, expected, 0.05f))
                            throw new AssertionError("processor gun " + (pos >> 16) + " angle " + gun.rotation);
                        if (column == 120) pointAims++;
                        else if (column == 134) objectAims++;
                        else reusedAims++;
                    }
                }
                if (in.available() != 0) throw new AssertionError("trailing building data");
            } else return false;
        } catch (Throwable ex) {
            failure = ex;
        }
        notifyAll();
        return true;
    }

    public synchronized void entity(SmokeJoin1597.Entities frame) {
        if (failure != null) return;
        try {
            Player me = frame.players.get(Vars.player.id);
            if (me == null || frame.ship(me) == null) {
                last = "player=" + Vars.player.id + " refs=" + frame.shipRefs + " units=" + frame.units.keySet();
                return;
            }
            if (team == 0) {
                team = me.team().id;
                System.out.println("ORDERS confirmed team=" + team);
            }
            if (team != me.team().id) throw new AssertionError("changed team");
            if (team != 1 && team != 5) throw new AssertionError("unexpected team " + team);
            Unit dagger = null, enemy = null;
            for (Unit u : frame.units.values()) {
                if (u.team == Team.sharded && u.type == UnitTypes.dagger) dagger = u;
                if (u.team.id == 5 && u.spawnedByCore) enemy = u;
            }
            if (dagger == null || enemy == null || frame.players.size() != 2) {
                last = "ships=" + frame.shipRefs + " units=" + frame.units.values().stream()
                    .map(u -> u.id + "/" + u.type.name + "/" + u.team.id + "/" + u.spawnedByCore).toList();
                return;
            }
            if (!(frame.controllers.get(dagger.id) instanceof CommandAI ai))
                throw new AssertionError("missing Dagger controller " + frame.controllers.get(dagger.id));
            if (!ai.hasStance(UnitStance.holdFire)) throw new AssertionError("lost hold fire");
            if (actor == 0) {
                actor = dagger.id;
                target = enemy.id;
                origin = enemy.x;
            }
            if (target != enemy.id || actor != dagger.id) throw new AssertionError("changed body");
            pilot = enemy;
            int locked = ai.attackTarget instanceof Unit u ? u.id : ai.readAttackTarget;
            int queued = ai.commandQueue.size == 1 && ai.commandQueue.first() instanceof Unit u ? u.id : -1;
            last = "ship=" + target + " pos=" + enemy.x + "," + enemy.y
                + " lock=" + locked + " queue=" + queued + " destination=" + ai.targetPos;
            var expected = switch (core) {
                case "bastion" -> UnitTypes.evoke;
                case "citadel" -> UnitTypes.incite;
                case "acropolis" -> UnitTypes.emanate;
                default -> UnitTypes.alpha;
            };
            if (enemy.type != expected) throw new AssertionError("wrong core ship " + enemy.type);
            if (cargo) {
                var ship = (Payloadc) enemy;
                last += " cargo=" + ship.payloads().size;
                if (ship.hasPayload()) {
                    if (ship.payloads().size != 1 ||
                        !(ship.payloads().first() instanceof mindustry.world.blocks.payloads.BuildPayload b) ||
                        b.block() != Blocks.berylliumWall)
                        throw new AssertionError("unexpected cargo " + ship.payloads());
                    loaded++;
                } else {
                    if (ai.targetPos != null && ai.targetPos.epsilonEquals(184f, 666f, .1f))
                        armed = true;
                    if (locked == -1 && ai.commandQueue.isEmpty() && ai.targetPos == null) {
                        if (attempts == 3) dropped++;
                        else if (armed) unladen++;
                    }
                }
            }
            if (locked == target && queued == target && ai.targetPos != null
                    && ai.targetPos.epsilonEquals(enemy.x, enemy.y, .1f)) {
                if (attempts == 1 || attempts == 2) {
                    if (!((Payloadc)enemy).hasPayload()) throw new AssertionError("lost protected cargo");
                    retained++;
                }
                followed++;
                if (enemy.x - origin >= 48f) moved++;
            }
            if (locked == -1 && ai.commandQueue.isEmpty() && ai.targetPos != null
                    && ai.targetPos.epsilonEquals(232f, 768f, .1f)) cleared++;
        } catch (Throwable ex) {
            failure = ex;
        }
        notifyAll();
    }

    private synchronized void command(Client client, boolean attack, boolean queue) {
        var order = new CommandUnitsCallPacket();
        order.unitIds = new int[]{actor};
        order.unitTarget = attack ? pilot : null;
        order.posTarget = attack ? new Vec2(160f, 630f) : new Vec2(232f, 768f);
        order.queueCommand = queue;
        order.finalBatch = true;
        client.sendTCP(order);
    }

    private synchronized void mark(Client client) {
        var order = new CommandUnitsCallPacket();
        order.unitIds = new int[]{actor};
        order.posTarget = new Vec2(184f, 666f);
        order.finalBatch = true;
        client.sendTCP(order);
    }

    private void pickup(Client client) throws Exception {
        if (team == 1) mark(client);
        until("marker", () -> armed);
        meet("armed");
        if (team == 1) command(client, true, false);
        until("bare ship loses lock", () -> unladen >= 3);
        meet("unladen");
        if (team == 5) {
            var take = new RequestBuildPayloadCallPacket();
            take.build = Vars.world.tile(79, 100).build;
            if (take.build == null || take.build.block != Blocks.berylliumWall)
                throw new AssertionError("missing pickup");
            client.sendTCP(take);
        }
        until("loaded", () -> loaded >= 3);
        meet("loaded");
    }

    private void drop(Client client) throws Exception {
        if (!Vars.world.tile(83, 100).solid() || Vars.world.tile(84, 100).block() != Blocks.air)
            throw new AssertionError("invalid drop sites");
        for (int x : new int[]{79, 83, 84}) {
            meet("drop-" + x);
            if (team == 5) {
                var drop = new RequestDropPayloadCallPacket();
                drop.x = x * 8f;
                drop.y = 100 * 8f;
                client.sendTCP(drop);
            }
            if (x == 84) until("free site loses lock", () -> dropped >= 3);
            else until("denied drop at " + x, () -> attempts == (x == 79 ? 1 : 2) && retained >= 3);
        }
        meet("dropped");
    }

    public void run(Client client) throws Exception {
        until("join", () -> pilot != null);
        meet("ready");
        if (cargo) pickup(client);
        if (team == 1) {
            command(client, true, false);
            command(client, true, true);
            command(client, true, true);
        }
        until("attack", () -> followed >= 3);
        meet("tracking");
        if (team == 5) {
            for (int i = 1; i <= 72; i++) {
                var input = SmokeJoin1597.snapshot(client, i, 0);
                input.unitID = target;
                input.x = origin + Math.min(i, 56);
                input.viewX = 480f;
                client.sendUDP(input);
                Thread.sleep(40);
            }
        }
        until("movement", () -> moved >= 3 && elapsed >= 361 && blocks > 0
            && pointAims > 0 && objectAims > 0 && reusedAims > 0);
        meet("tracked");
        if (cargo) drop(client);
        if (team == 1) command(client, false, false);
        until("clear", () -> cleared >= 3);
        meet("cleared");
        System.out.println("SMOKE_OK orders client=" + Version.buildString() + " team=" + team +
            " target=" + target + " ticks=" + (int)elapsed + " blocks=" + blocks +
            " moved=" + moved + " cleared=1 core=" + core + " drops=" + attempts
            + " point=" + pointAims + " object=" + objectAims + " reused=" + reusedAims);
    }
}
