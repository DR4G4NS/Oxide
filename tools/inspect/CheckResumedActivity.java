import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.gen.*;
import mindustry.io.SaveIO;
import mindustry.logic.LAccess;
import mindustry.world.Tile;

/** Save real triggers and mining tiles, then observe the cold controller.
 * The first frame may be read before the simulation takes a single step. */
public final class CheckResumedActivity {
    static void record(DataOutputStream out, Unit unit, boolean sync) throws IOException {
        var bytes = new ByteArrayOutputStream();
        var writes = Writes.get(new DataOutputStream(bytes));
        if (sync) unit.writeSync(writes); else unit.write(writes);
        out.writeInt(bytes.size());
        bytes.writeTo(out);
    }

    static void verify(Path dir) throws Exception {
        int bodies=0, armed=0, mining=0, reset=0;
        for (int offset : new int[]{0, 35}) {
            CheckWorldSave.load(dir.resolve("motion.msav"));
            String prefix = "activity-" + offset;
            int x=60+offset;
            Vars.world.tiles.set(x,60,new Tile(x,60,33,mindustry.content.Blocks.oreLead.id,0));
            // Naval units die before the controller runs on a land tile.
            Vars.world.tiles.set(65,60,new Tile(65,60,21,0,0));
            for (var unit : Groups.unit) {
                if (unit.type.naval) unit.set(520f,480f);
                unit.vel.setZero();
                unit.controlWeapons(true);
                unit.aim(555f, 555f);
                unit.mineTile = Vars.world.tile(x,60);
                for (var mount : unit.mounts) if (mount.shoot) armed++;
            }
            Path save = dir.resolve(prefix+".msav");
            SaveIO.write(new arc.files.Fi(save.toFile()));
            CheckWorldSave.load(save);
            if (Groups.unit.size()!=65) throw new AssertionError("restored count");
            Time.delta=1f;
            try (var out = new DataOutputStream(new BufferedOutputStream(Files.newOutputStream(dir.resolve(prefix+".bin"))))) {
                var actors = Groups.unit.copy();
                for (var unit : actors) {
                    bodies++;
                    out.writeInt(unit.id);
                    record(out, unit, false);
                    record(out, unit, true);
                    if (!unit.isShooting || unit.mineTile==null || unit.aimX!=0f || unit.aimY!=0f)
                        throw new AssertionError("activity on read "+unit.type);
                    for (var mount : unit.mounts) {
                        if (mount.shoot || mount.rotate || mount.aimX!=0 || mount.aimY!=0)
                            throw new AssertionError("mount on read "+unit.type);
                        reset++;
                    }
                }
                for (var unit : actors) {
                    unit.update();
                    if (unit.type.naval && unit.dead) throw new AssertionError("stranded "+unit.type);
                    out.writeBoolean(unit.isShooting);
                    out.writeInt(unit.mineTile==null?-1:unit.mineTile.pos());
                    out.writeFloat(unit.mineTimer);
                    out.writeBoolean(unit.sense(LAccess.mining)!=0.);
                    if (unit.mineTile!=null) mining++;
                }
            }
        }
        if (bodies!=130 || armed==0 || mining==0) throw new AssertionError("incomplete activities "+bodies+" "+armed+" "+mining);
        System.out.println("OK resumed activity bodies="+bodies+" armed="+armed+" cleared="+reset+" mining="+mining);
    }
}
