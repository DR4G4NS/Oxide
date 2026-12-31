import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.NetServer;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Administration.Config;

/** Exercise remote controllers without the snapSync used in target-only checks.
 * Pin only the two clocks. The JAR computes movement, angles and interpolation.
 */
final class CheckInterpolation {
    int packets, steps, displaced, distinct, extrapolated, ignored;

    void receive(DataInputStream in, Player player, int seq) throws IOException {
        var u = player.unit();
        int spacing = in.readInt();
        Config.strict.set(in.readBoolean());
        int who = in.readInt();
        boolean dead = in.readBoolean();
        float x = in.readFloat(), y = in.readFloat();
        float rotation = in.readFloat(), base = in.readFloat();
        float startX = u.x, startY = u.y;
        // Retry the same accepted sequence if the millisecond changed
        // during clientSnapshot. Each attempt starts at the same point.
        boolean captured = false;
        for (int attempt = 0; attempt < 100; attempt++) {
            u.set(startX, startY);
            long now = Time.millis();
            u.lastUpdated(now - spacing);
            player.con.lastReceivedClientTime = seq == 1 ? 0 : now - spacing;
            NetServer.clientSnapshot(player, seq, who, dead, x, y, 0, 0,
                rotation, base, 0, 0, null, false, false, false, true, null, 0, null, 0, 0, 0, 0);
            if (now == Time.millis()) {
                captured = true;
                break;
            }
        }
        if (!captured || player.con.lastReceivedClientSnapshot != seq || u.updateSpacing() != spacing)
            throw new AssertionError("clock mismatch at packet " + seq + " spacing " + u.updateSpacing());
        if (dead || who != u.id) ignored++;
        packets++;
    }

    void sample(DataInputStream in, Player p) throws IOException {
        Unit u = p.unit();
        int age = in.readInt();
        float dx = in.readFloat(), dy = in.readFloat();
        u.trns(dx, dy);
        if (dx != 0 || dy != 0) displaced++;
        p.update();
        String key = u.type + " step=" + steps + " age=" + age + " interval=" + u.updateSpacing();
        CheckTerrain.equal(key + " player x", in.readFloat(), p.x);
        CheckTerrain.equal(key + " player y", in.readFloat(), p.y);
        if (u.updateSpacing() > 0 && age > u.updateSpacing()) extrapolated++;
        for (int attempt = 0; ; attempt++) {
            if (attempt == 100) throw new AssertionError(key + " could not pin interpolation clock");
            long now = Time.millis();
            u.lastUpdated(now - age);
            u.interpolate();
            if (now == Time.millis()) break;
        }
        CheckTerrain.equal(key + " body x", in.readFloat(), u.x);
        CheckTerrain.equal(key + " body y", in.readFloat(), u.y);
        CheckTerrain.equal(key + " rotation", in.readFloat(), u.rotation);
        CheckTerrain.equal(key + " base", in.readFloat(), u instanceof Mechc m ? m.baseRotation() : 0f);
        if (u.x != p.x || u.y != p.y) distinct++;
        steps++;
    }

    void pilot(DataInputStream in) throws IOException {
        var p = Player.create();
        p.team(Team.sharded);
        p.con = new CheckPlayerMotion.Local();
        p.con.player = p;
        p.add();
        var u = Vars.content.unit(in.readShort()).create(p.team());
        u.id = in.readInt();
        u.set(512f, 512f);
        u.rotation = 350f;
        if (u instanceof Mechc m) m.baseRotation(20f);
        u.add();
        p.unit(u);
        if (!u.isRemote()) throw new AssertionError("remote unit required");
        for (int seq = 1; seq <= 96; seq++) {
            receive(in, p, seq);
            for (int j = 0; j < 5; j++) sample(in, p);
            if (seq % 8 == 0) u.snapInterpolation();
        }
        p.clearUnit();
        u.remove();
        p.remove();
    }

    String run(Path dir) throws IOException {
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("interpolation.bin"))))) {
            while (in.available() > 0) pilot(in);
        }
        if (packets != 384 || steps != 1920 || displaced != 768 || distinct <= displaced
                || extrapolated == 0 || ignored == 0)
            throw new AssertionError("incomplete remote motion fixture");
        return " remote=" + packets + " steps=" + steps + " shifted=" + displaced
            + " distinct=" + distinct + " extrapolated=" + extrapolated + " ignored=" + ignored;
    }
}
