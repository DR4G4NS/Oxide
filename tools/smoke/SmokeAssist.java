import arc.net.Client;
import arc.util.io.Reads;
import java.io.ByteArrayInputStream;
import java.io.DataInputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.concurrent.TimeUnit;
import java.util.function.BooleanSupplier;
import mindustry.Vars;
import mindustry.ai.UnitCommand;
import mindustry.ai.types.CommandAI;
import mindustry.content.Blocks;
import mindustry.content.UnitTypes;
import mindustry.core.Version;
import mindustry.entities.units.BuildPlan;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;

/** Observe two server-side builders sharing a construction. Each peer
 * consumes only network data, without predicting any of the work. */
final class SmokeAssist implements SmokeJoin1597.OrderProbe {
    private static final int X = 50, Y = 100, SITE = (X << 16) | Y;
    private final Path folder;
    private final boolean owner;
    private int pilot, helper, seq, phase, finishes, copper = -1;
    private int frames, snapshots, idle;
    private float clock = Float.NaN, start = Float.NaN, elapsed;
    private boolean commanded;
    private Throwable failure;

    SmokeAssist(String[] args) {
        folder = Path.of(args[2]);
        owner = args[1].equals("assist-" + args[3]);
    }

    private void meet(String stage) throws Exception {
        Files.createFile(folder.resolve(stage + "-" + owner));
        SmokeJoin1597.awaitGate(folder.resolve(stage + "-" + !owner).toString());
    }

    private synchronized void until(String stage, BooleanSupplier done) throws Exception {
        long end = System.nanoTime() + TimeUnit.SECONDS.toNanos(20);
        while (failure == null && !done.getAsBoolean() && System.nanoTime() < end) wait(100);
        if (failure != null || !done.getAsBoolean())
            throw new AssertionError(stage + " pilot=" + pilot + " helper=" + helper
                + " frames=" + frames + " blocks=" + snapshots + " copper=" + copper
                + " ticks=" + elapsed + " finishes=" + finishes + " idle=" + idle, failure);
    }

    public synchronized void entity(SmokeJoin1597.Entities frame) {
        if (failure != null || frame.players.size() != 2) return;
        try {
            for (Player p : frame.players.values()) {
                if (owner != (p.id == Vars.player.id)) continue;
                Unit ship = frame.ship(p);
                if (ship == null) return;
                if (ship.type != UnitTypes.alpha || ship.team != Team.sharded ||
                        pilot != 0 && pilot != ship.id) throw new AssertionError("expected Alpha " + pilot + " got " + ship);
                pilot = ship.id;
            }
            for (Unit u : frame.units.values()) {
                if (u.type != UnitTypes.poly) continue;
                if (helper != 0 && helper != u.id) throw new AssertionError("changed helper");
                helper = u.id;
                if (!(frame.controllers.get(u.id) instanceof CommandAI ai))
                    throw new AssertionError("expected a commandable Poly");
                commanded = ai.currentCommand() == UnitCommand.assistCommand;
                if (phase == 0) continue;
                if (u.plans.isEmpty()) {
                    if (finishes == phase) idle++;
                    continue;
                }
                var plan = u.plans.first();
                if (!commanded || !u.updateBuilding || u.plans.size != 1 || plan.x != X || plan.y != Y
                        || plan.breaking != (phase == 2) || !plan.breaking && plan.block != Blocks.copperWallLarge)
                    throw new AssertionError("unexpected assistance " + plan);
                if (Float.isNaN(start)) start = clock;
                elapsed = start - clock;
                frames++;
            }
        } catch (Throwable ex) {
            failure = ex;
        }
        notifyAll();
    }

    private void block(BlockSnapshotCallPacket frame) throws Exception {
        frame.handled();
        var in = new DataInputStream(new ByteArrayInputStream(frame.data));
        for (int i = 0; i < frame.amount; i++) {
            int pos = in.readInt();
            var block = Vars.content.block(in.readShort());
            var build = block.newBuilding().create(block, Team.sharded);
            build.readSync(Reads.get(in), build.version());
            if (pos != SITE || frames == 0 || finishes == phase) continue;
            if (!(build instanceof ConstructBuild site) || site.current != Blocks.copperWallLarge
                    || !(site.progress > 0 && site.progress < 1))
                throw new AssertionError("bad construction snapshot " + build);
            snapshots++;
        }
        if (in.available() != 0) throw new AssertionError("trailing block bytes");
    }

    private void complete(int stage, Unit by) {
        if (phase != stage || finishes != stage - 1 || by == null || by.id != pilot)
            throw new AssertionError("wrong finish " + by + " expected " + pilot + " phase=" + phase);
        finishes++;
    }

    public synchronized boolean packet(Object packet) {
        try {
            if (packet instanceof StateSnapshotCallPacket state) {
                state.handled();
                clock = state.waveTime;
                copper = SmokeJoin1597.coreInventory(state)[0];
            } else if (packet instanceof BlockSnapshotCallPacket frame) {
                block(frame);
            } else if (packet instanceof ConstructFinishCallPacket done) {
                done.handled();
                if (done.tile != null && done.tile.pos() == SITE && done.block == Blocks.copperWallLarge)
                    complete(1, done.builder);
            } else if (packet instanceof DeconstructFinishCallPacket done) {
                done.handled();
                if (done.tile != null && done.tile.pos() == SITE && done.block == Blocks.copperWallLarge)
                    complete(2, done.builder);
            } else return false;
        } catch (Throwable ex) {
            failure = ex;
        }
        notifyAll();
        return true;
    }

    private void task(Client client, int stage) throws Exception {
        synchronized (this) {
            phase = stage;
            frames = snapshots = idle = 0;
            start = Float.NaN;
            elapsed = 0;
        }
        meet("begin-" + stage);
        if (owner) {
            long end = System.nanoTime() + TimeUnit.SECONDS.toNanos(18);
            while (System.nanoTime() < end) {
                synchronized (this) {
                    if (failure != null || finishes == stage) break;
                }
                var input = SmokeJoin1597.snapshot(client, ++seq, 0);
                input.unitID = pilot;
                input.building = true;
                input.plans.add(stage == 1 ? new BuildPlan(X, Y, 0, Blocks.copperWallLarge) : new BuildPlan(X, Y));
                client.sendUDP(input);
                Thread.sleep(80);
            }
            var clear = SmokeJoin1597.snapshot(client, ++seq, 0);
            clear.unitID = pilot;
            client.sendUDP(clear);
        }
        until("stage " + stage, () -> finishes == stage && idle >= 3 && copper == (stage == 1 ? 476 : 488));
        meet("done-" + stage);
        synchronized (this) {
            // A lone Alpha needs 1,152 ticks at 1/8 speed. A Poly and an
            // Alpha need about 640 ticks, allowing for target acquisition.
            if (!(elapsed > 360 && elapsed < 850) || frames < 40 || snapshots < 1)
                throw new AssertionError("assist ticks=" + elapsed + " frames=" + frames + " blocks=" + snapshots);
            System.out.println("ASSIST_STAGE " + stage + " ticks=" + (int)elapsed + " frames=" + frames
                + " blocks=" + snapshots + " copper=" + copper);
        }
    }

    public void run(Client client) throws Exception {
        until("join", () -> pilot != 0 && helper != 0 && copper == 500);
        meet("confirmed");
        if (owner) {
            var order = new SetUnitCommandCallPacket();
            order.unitIds = new int[] {helper};
            order.command = UnitCommand.assistCommand;
            client.sendTCP(order);
        }
        until("command", () -> commanded);
        task(client, 1);
        task(client, 2);
        System.out.println("SMOKE_OK assist client=" + Version.buildString() + " owner=" + owner
            + " pilot=" + pilot + " helper=" + helper + " finishes=" + finishes);
    }
}
