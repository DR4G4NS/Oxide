import arc.util.Ratekeeper;
import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.game.Team;
import mindustry.gen.Player;
import mindustry.net.Net;

/** Replay one client's logical millisecond clock through the generated
 * TransferInventory handler. The handler still chooses the interval and
 * cap, and Arc performs the window reset and admission on every call. */
final class CheckDepositRate extends Ratekeeper {
    private int now, start = -1, requests;
    private boolean admitted;

    @Override public boolean allow(long spacing, int cap){
        int count = occurences;
        for(int attempt = 0; attempt < 100; attempt++){
            long before = Time.millis();
            lastTime = start < 0 ? 0 : before - (now - start);
            occurences = count;
            boolean result = super.allow(spacing, cap);
            // Retry only a clock boundary inside Ratekeeper.allow itself.
            if(Time.millis() != before) continue;
            if(lastTime == before) start = now;
            requests++;
            admitted = result;
            return result;
        }
        throw new AssertionError("could not sample a single millisecond");
    }

    static void verify(Path root) throws Exception {
        Vars.world.setGenerating(true);
        mindustry.gen.Groups.clear();
        CheckShipping.init();
        Vars.world.setGenerating(false);
        var core = CheckCoreStorage.put(16, 18, Blocks.coreShard, Team.sharded);
        core.items.set(Items.copper, 0);
        var actor = CheckItemActions.actor;
        actor.uuid = "deposit-window";
        var p = actor.player = Player.create();
        p.con = actor;
        p.name = "depositor";
        p.team(core.team);
        var rate = new CheckDepositRate();
        p.itemDepositRate = rate;
        var unit = UnitTypes.alpha.create(core.team);
        unit.set(core);
        unit.add();
        p.unit(unit);
        p.set(core);
        var bytes = java.nio.ByteBuffer.allocate(4).putInt(core.pos()).array();
        Net previous = Vars.net;
        try(var in = new DataInputStream(Files.newInputStream(root.resolve("cooldowns.bin")))){
            Vars.net = CheckItemActions.network;
            for(int i = 1; i <= 16; i++){
                rate.now = in.readInt();
                Vars.state.rules.itemDepositCooldown = in.readFloat();
                boolean expected = in.readBoolean();
                unit.stack.set(Items.copper, 1);
                var packet = Net.newPacket((byte)150);
                packet.read(new Reads(new DataInputStream(new ByteArrayInputStream(bytes))), bytes.length);
                CheckForwarding.actual.clear();
                Vars.net.handleServerReceived(actor, packet);
                if(rate.requests != i || rate.admitted != expected || unit.stack.amount != (expected ? 0 : 1)
                    || core.items.get(Items.copper) != in.readInt()){
                    throw new AssertionError("deposit " + i + " at " + rate.now + " ms with " +
                        Vars.state.rules.itemDepositCooldown + " s, expected=" + expected + " rate=" + rate.admitted);
                }
            }
            if(in.read() != -1) throw new AssertionError("extra deposits");
            System.out.println("OK deposit windows=" + rate.requests + " stock=" + core.items.get(Items.copper));
        }finally{
            Vars.net = previous;
            unit.remove();
            CheckForwarding.actual.clear();
        }
    }
}
