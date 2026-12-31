import arc.net.Client;
import arc.util.io.Reads;
import java.io.ByteArrayInputStream;
import java.io.DataInputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.concurrent.TimeUnit;
import java.util.function.BooleanSupplier;
import mindustry.Vars;
import mindustry.ai.types.CommandAI;
import mindustry.ai.types.LogicAI;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;

/** Two independent clients watch the same possessed mech. The pilot holds
 * the trigger throughout. Only the host filters it while the mech flies. */
final class SmokeLift implements SmokeJoin1597.OrderProbe {
    private final Path folder;
    private Unit nova;
    private int team, owner, body, seq, cycles, air, ground, transit, blocks, held;
    private int miner, bound, free, copper, starting;
    private float first = Float.NaN, elapsed;
    private boolean ready;
    private String last = "waiting for players";
    private Throwable failure;

    SmokeLift(String[] args){ folder = Path.of(args[2]); }

    private void meet(String phase) throws Exception {
        Files.createFile(folder.resolve(phase + "-" + team));
        SmokeJoin1597.awaitGate(folder.resolve(phase + "-" + (team == 1 ? 5 : 1)).toString());
    }

    private synchronized void until(String phase, BooleanSupplier done) throws Exception {
        long end = System.nanoTime() + TimeUnit.SECONDS.toNanos(18);
        while(failure == null && !done.getAsBoolean() && System.nanoTime() < end) wait(75);
        if(failure != null || !done.getAsBoolean())
            throw new AssertionError(phase + " team=" + team + " " + last +
                " ticks=" + elapsed + " blocks=" + blocks + " miner=" + miner + " bound=" + bound +
                " free=" + free + " copper=" + copper, failure);
    }

    public synchronized boolean packet(Object packet) {
        try {
            if(packet instanceof StateSnapshotCallPacket state){
                state.handled();
                if(held >= 3 && free > 0){
                    if(Float.isNaN(first)) first = state.waveTime;
                    elapsed = first - state.waveTime;
                }
            }else if(packet instanceof BlockSnapshotCallPacket frame){
                frame.handled();
                var in = new DataInputStream(new ByteArrayInputStream(frame.data));
                for(int i = 0; i < frame.amount; i++){
                    int pos = in.readInt();
                    var block = Vars.content.block(in.readShort());
                    var b = block.newBuilding().create(block, Team.sharded);
                    b.readSync(Reads.get(in), b.version());
                    if(pos == ((45 << 16) | 100) && held >= 3 && free > 0){
                        if(block != Blocks.duo) throw new AssertionError("changed sync site");
                        blocks++;
                    }
                }
                if(in.available() != 0) throw new AssertionError("trailing block data");
            }else return false;
        }catch(Throwable e){ failure = e; }
        notifyAll();
        return true;
    }

    private void harvest(SmokeJoin1597.Entities frame, Unit u){
        if(miner != 0 && miner != u.id) throw new AssertionError("replaced miner");
        miner = u.id;
        if(u.flag != 571 && bound == 0) return;
        if(u.flag != 571 || u.team != Team.sharded || u.mineTile == null ||
            u.mineTile.x != 47 || u.mineTile.y != 100)
            throw new AssertionError("lost mine tile " + u.mineTile + " flag=" + u.flag);
        var control = frame.controllers.get(miner);
        if(control instanceof LogicAI){
            if(free > 0) throw new AssertionError("acquired again");
            bound++;
            starting = u.stack.amount;
        }else if(control instanceof CommandAI){
            free++;
        }else throw new AssertionError("miner controller " + control);
        if(u.stack.amount < copper || (u.stack.amount > 0 && u.stack.item != Items.copper))
            throw new AssertionError("unexpected cargo " + u.stack);
        copper = u.stack.amount;
    }

    public synchronized void entity(SmokeJoin1597.Entities frame){
        if(failure != null) return;
        try {
            var me = frame.players.get(Vars.player.id);
            if(me == null) return;
            if(team == 0){
                team = me.team().id;
                if(team != 1 && team != 5) throw new AssertionError("team " + team);
                System.out.println("LIFT confirmed team=" + team);
            }
            if(me.team().id != team) throw new AssertionError("changed team");
            for(var p : frame.players.values()){
                if(Groups.player.getByID(p.id) == null) Groups.player.add(p);
                if(p.team() == Team.sharded){
                    if(owner != 0 && owner != p.id) throw new AssertionError("new pilot");
                    owner = p.id;
                }
            }
            for(var u : frame.units.values()){
                if(u.type == UnitTypes.pulsar) harvest(frame,u);
                if(u.type != UnitTypes.nova) continue;
                if(body != 0 && body != u.id) throw new AssertionError("replaced Nova");
                body = u.id;
                nova = u;
                if(Groups.unit.getByID(body) == null) Groups.unit.add(u);
            }
            if(nova == null || frame.players.size() != 2 || owner == 0) return;
            ready = true;
            var pilot = frame.players.get(owner);
            var ref = frame.shipRefs.get(owner);
            var controller = frame.controllers.get(body);
            var unit = frame.units.get(body);
            last = "body=" + body + " ref=" + ref + " player=" + owner + " controller=" + controller;
            if(unit == null || ref == null || ref != body ||
                !(controller instanceof Player p) || p.id != owner){
                if(held >= 3) throw new AssertionError("lost pilot " + last);
                return;
            }
            held++;
            if(unit.spawnedByCore || unit.team != Team.sharded || unit.mounts.length != 2)
                throw new AssertionError("invalid Nova");
            int ships = 0;
            for(var u : frame.units.values()) if(u.team == Team.sharded && u.spawnedByCore) ships++;
            if(held >= 3 && ships != 0) throw new AssertionError("duplicate avatar");
            last += " height=" + unit.elevation + " boost=" + pilot.boosting +
                " trigger=" + pilot.shooting + "/" + unit.isShooting + "/" + unit.mounts[0].shoot;
            if(unit.elevation > 0f && unit.elevation < 1f) transit++;
            if(unit.elevation == 1f && pilot.boosting && !pilot.shooting &&
                !unit.isShooting && !unit.mounts[0].shoot && !unit.mounts[1].shoot) air++;
            if(unit.elevation == 0f && !pilot.boosting && pilot.shooting &&
                unit.isShooting && unit.mounts[0].shoot && unit.mounts[1].shoot) ground++;
        }catch(Throwable e){ failure = e; }
        finally { notifyAll(); }
    }

    private synchronized void claim(Client client){
        var packet = new UnitControlCallPacket();
        packet.unit = nova;
        client.sendTCP(packet);
    }

    private void phase(Client client, boolean boost) throws Exception {
        String key = (boost ? "up-" : "down-") + cycles;
        int start;
        synchronized(this){ start = boost ? air : ground; }
        if(team == 1){
            for(int i = 0; i < 36; i++){
                var input = SmokeJoin1597.snapshot(client, ++seq, 0);
                input.unitID = body;
                input.x = 392f;
                input.pointerX = 492f;
                input.boosting = boost;
                input.shooting = true;
                client.sendUDP(input);
                Thread.sleep(40);
            }
        }
        until(key, () -> (boost ? air : ground) >= start + 3);
        meet(key);
    }

    public void run(Client client) throws Exception {
        until("join", () -> ready);
        meet("joined");
        if(team == 1) claim(client);
        until("possession", () -> held >= 3);
        meet("owner");
        for(cycles = 0; cycles < 3; cycles++){
            phase(client, true);
            phase(client, false);
        }
        until("periodic sync", () -> elapsed >= 361 && blocks > 0 && transit > 0 &&
            bound >= 2 && free >= 10 && copper - starting >= 10);
        meet("complete");
        System.out.println("SMOKE_OK lift client=" + Version.buildString() + " team=" + team +
            " owner=" + owner + " body=" + body + " cycles=" + cycles + " ticks=" + (int)elapsed +
            " blocks=" + blocks + " air=" + air + " ground=" + ground + " transit=" + transit +
            " miner=" + miner + " bound=" + bound + " free=" + free + " copper=" + (copper - starting));
    }
}
