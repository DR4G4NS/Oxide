import arc.net.Client;
import arc.util.io.Reads;
import java.io.ByteArrayInputStream;
import java.io.DataInputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.concurrent.TimeUnit;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.content.Items;
import mindustry.content.UnitTypes;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;

/** Two independent ArcNet clients contend for one unit. The files coordinate
 * the test clients only. Every observation comes from an EntitySnapshot. */
final class SmokeContest {
    static final int DAGGER = 3_000_000;
    static final String LOGIC = "logic";
    final Path folder;
    final String me, other, leaver;
    private Unit last;
    private String owner;
    private int same, frames, seq;
    private Throwable failure;
    private boolean watching;

    SmokeContest(String[] args) {
        folder = Path.of(args[2]);
        leaver = args[3];
        me = args[1].substring("contest-".length());
        other = me.equals("target") ? "previous" : "target";
    }

    private void meet(String stage) throws Exception {
        Files.createFile(folder.resolve(stage + "-" + me));
        SmokeJoin1597.awaitGate(folder.resolve(stage + "-" + other).toString());
    }

    synchronized void accept(EntitySnapshotCallPacket packet) {
        if (!watching || failure != null) return;
        try {
            byte[] bytes = (byte[])SmokeJoin1597.ENTITY_PACKET_DATA.get(packet);
            var in = new DataInputStream(new ByteArrayInputStream(bytes));
            if (in.readUnsignedShort()!=1 || in.readUnsignedShort()!=in.available()
                || in.readInt()!=DAGGER) return;
            var unit = UnitTypes.dagger.create(Team.sharded);
            if (unit.classId()!=in.readUnsignedByte()) throw new AssertionError("unexpected chassis");
            unit.id = DAGGER;
            unit.readSync(Reads.get(in));
            unit.snapSync();
            if (in.available()!=0 || unit.type!=UnitTypes.dagger || unit.team!=Team.sharded)
                throw new AssertionError("invalid unit frame");
            if (unit.stack.item!=Items.lead || unit.stack.amount!=3 || unit.flag!=37d)
                throw new AssertionError("lost cargo or processor state");
            if (!(unit.x>=368f && unit.x<=416f && unit.y==800f))
                throw new AssertionError("stale input moved the Dagger to " + unit.x + "," + unit.y);
            String current = null;
            if (unit.controller() instanceof LogicAI) current = LOGIC;
            if (unit.controller() instanceof Player p) current = p.id == Vars.player.id ? me : other;
            same = current!=null && current.equals(owner) && last!=null && last.x==unit.x ? same+1 : 1;
            last = unit;
            owner = current;
            frames++;
        } catch (Throwable problem) {
            failure = problem;
        }
        notifyAll();
    }

    // Require a run of fresh matching frames. A late UDP datagram from
    // the prior phase cannot serve as an acknowledgment.
    private synchronized String settled(String want, float x) throws Exception {
        long end = System.nanoTime() + TimeUnit.SECONDS.toNanos(6);
        same = 0;
        while (failure == null && System.nanoTime()<end) {
            if (same>=4 && last.x==x && owner!=null &&
                    (want==null ? !owner.equals(LOGIC) : want.equals(owner))) return owner;
            wait(100);
        }
        throw new AssertionError(me + " expected " + want + " at " + x + ", saw " + owner
            + " at " + (last==null ? "?" : last.x) + " frames=" + frames, failure);
    }

    private synchronized void claim(Client client) {
        var packet = new UnitControlCallPacket();
        packet.unit = last;
        client.sendTCP(packet);
    }

    private void motion(Client client, int id, float x) {
        var packet = SmokeJoin1597.snapshot(client, id, 0);
        packet.unitID = DAGGER;
        packet.x = x;
        client.sendUDP(packet);
    }

    void run(Client client) throws Exception {
        Files.writeString(folder.resolve(me + ".id"), String.valueOf(Vars.player.id));
        meet("joined");
        // TypeIO.readController resolves player references via Groups.player.
        // This small client does not run the full rendering/entity loop.
        var peer = Player.create();
        peer.id = Integer.parseInt(Files.readString(folder.resolve(other + ".id")));
        if (peer.id == Vars.player.id) throw new AssertionError("shared player ID");
        synchronized (this) {
            if (Groups.player.getByID(peer.id)==null) Groups.player.add(peer);
            watching = true;
        }
        float x = 392f;
        String previous = null;
        StringBuilder pilots = new StringBuilder();
        for (int turn=0; turn<4; turn++) {
            settled(LOGIC, x);
            meet("ready-" + turn);
            // Race on even turns. On odd turns the previous winner waits
            // until the other client controls the unit before trying again.
            if (turn%2==0 || !me.equals(previous)) claim(client);
            String pilot = settled(null, x);
            if (turn%2==1 && pilot.equals(previous))
                throw new AssertionError("previous pilot kept control");
            pilots.append(pilot.charAt(0));
            System.out.println("CONTROL turn=" + turn + " pilot=" + pilot + " x=" + x);
            meet("claimed-" + turn);
            boolean driving = me.equals(pilot);
            float target = pilot.equals("target") ? 416f : 368f;
            int stale = seq + 1;
            for (int n=1; n<=32; n++) {
                if (!driving && n%11==0) claim(client);
                float next = x + (target-x)*Math.min(n, 20)/20f;
                motion(client, ++seq, driving ? next : 512f);
                Thread.sleep(40);
            }
            for (int n=0; n<6; n++) motion(client, stale, 510f);
            settled(pilot, target);
            meet("moved-" + turn);
            if (driving) client.sendTCP(new UnitClearCallPacket());
            settled(LOGIC, target);
            // Only the former pilot sends late control inputs here.
            if (driving) for (int i=0; i<10; i++) motion(client, ++seq, 500f);
            meet("released-" + turn);
            x = target;
            previous = pilot;
        }
        settled(LOGIC, x);
        meet("observed");
        // The departing client closes its socket while it still owns
        // the Dagger. No UnitClear is sent on that connection.
        boolean leaving = me.equals(leaver);
        if (leaving) claim(client);
        settled(leaver, x);
        meet("departure");
        if (!leaving) {
            settled(LOGIC, x);
            claim(client);
            settled(me, x);
            for (int n=1; n<=24; n++) {
                motion(client, ++seq, x+(392f-x)*Math.min(n, 12)/12f);
                Thread.sleep(40);
            }
            settled(me, 392f);
            client.sendTCP(new UnitClearCallPacket());
            settled(LOGIC, 392f);
        }
        if (!client.isConnected()) throw new AssertionError("disconnected during handoff");
        synchronized (this) {
            watching = false;
            if (failure!=null) throw new AssertionError("unexpected final frame",failure);
            System.out.println("SMOKE_OK contest client=" + Version.buildString() + " pilots=" + pilots
                + " turns=4 retainedLead=3 logicReturns=4 frames=" + frames
                + " departure=" + (leaving ? "controlling" : "reclaimed"));
        }
    }
}
