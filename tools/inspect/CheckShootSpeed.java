import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.game.Team;
import mindustry.gen.Player;

/** The three speed-limited weapons should consult different motion
 * samples on a server-controlled and a remotely controlled unit. */
public final class CheckShootSpeed {
    static void compare(Path dir) throws Exception {
        int turns = 0, mounts = 0, mismatches = 0, launches = 0;
        try(var in = new DataInputStream(new BufferedInputStream(
            Files.newInputStream(dir.resolve("bullet-shoot-speed.bin"))))){
            while(in.available() != 0){
                CheckMounts.reset();
                var type = Vars.content.unit(in.readShort());
                boolean remote = in.readBoolean();
                Time.delta = in.readFloat();
                var u = type.create(Team.sharded);
                u.set(80f, 80f);
                u.rotation = 0f;
                u.add();
                if(remote) Player.create().unit(u);
                if(u.isRemote() != remote) throw new AssertionError("controller " + type);
                u.vel.set(in.readFloat(), in.readFloat());
                u.deltaX = in.readFloat();
                u.deltaY = in.readFloat();
                for(var m : u.mounts){
                    m.shoot = m.rotate = true;
                    m.aimX = 192f;
                    m.aimY = 80f;
                    m.weapon.update(u, m);
                    int shots = in.readInt();
                    float reload = in.readFloat();
                    if(shots != m.totalShots || reload != m.reload){
                        if(++mismatches <= 4)
                            System.err.println(type + " player=" + remote + " time=" + Time.delta +
                                " velocity=" + u.vel + " movement=" + u.deltaX + "," + u.deltaY +
                                " shots=" + shots + "/" + m.totalShots + " reload=" + reload + "/" + m.reload);
                    }
                    launches += m.totalShots;
                    mounts++;
                }
                turns++;
            }
        }
        CheckMounts.reset();
        Time.delta = 1f;
        String counts = " turns=" + turns + " mounts=" + mounts + " launches=" + launches;
        if(turns != 2304 || mounts != 3072 || launches != 1920 || mismatches != 0)
            throw new AssertionError("shoot speeds" + counts + " differences=" + mismatches);
        System.out.println("OK shoot speeds" + counts);
    }

    public static void main(String[] args) throws Exception {
        CheckTerrain.init();
        compare(Path.of(args[0]));
    }
}
