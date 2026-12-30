import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.entities.EntityCollisions;
import mindustry.entities.units.AIController;
import mindustry.gen.*;
import mindustry.io.SaveIO;
import mindustry.world.Tile;

/** Read two full saves, then compare the next unobstructed movement
 * step with AI steering disabled. Each body retains its loaded velocity. */
public final class CheckUnitResume {
    static int steps;

    static void motion(DataInputStream in, Unit u, String key) throws IOException {
        CheckTerrain.equal(key+" x", in.readFloat(), u.x);
        CheckTerrain.equal(key+" y", in.readFloat(), u.y);
        CheckTerrain.equal(key+" vx", in.readFloat(), u.vel.x);
        CheckTerrain.equal(key+" vy", in.readFloat(), u.vel.y);
    }

    static void verify(Path dir, String name, boolean save) throws Exception {
        CheckWorldSave.load(dir.resolve(name));
        if(Groups.unit.size()!=65) throw new AssertionError(name+" units "+Groups.unit.size());
        if(save) SaveIO.write(new arc.files.Fi(dir.resolve("motion-official.msav").toFile()));
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("movement.bin"))))){
            int i=0;
            for(var u:Groups.unit.copy()){
                int id=in.readInt(), kind=in.readShort();
                String key=name+" index "+i+" "+u.type.name;
                if(u.type.id!=kind || u.id!=id)
                    throw new AssertionError(key+" expected "+kind+"#"+id+" actual "+u.type.id+"#"+u.id);
                Time.delta=in.readFloat();
                motion(in, u, key);
                // Only the contact surface is controlled here. All sensors,
                // mounts and movement components come from the saved type.
                for(int y=55;y<=65;y++)for(int x=55;x<=65;x++)
                    Vars.world.tiles.set(x,y,new Tile(x,y,u.type.naval?21:33,0,0));
                u.controller(new AIController(){ @Override public void updateUnit(){} });
                u.update();
                motion(in, u, key+" after");
                i++;
                steps++;
            }
            if(in.read()!=-1) throw new AssertionError("extra unit records");
        }
    }

    static void duplicates(Path dir, String name, boolean save) throws Exception {
        CheckWorldSave.load(dir.resolve(name));
        if (Groups.unit.size() != 8) throw new AssertionError(name+" count "+Groups.unit.size());
        try (var in = new DataInputStream(Files.newInputStream(dir.resolve("duplicates.bin")))) {
            for (var unit : Groups.unit.copy()) {
                int kind = in.readShort(), id = in.readInt();
                if (unit.id != id || unit.type.id != kind || Groups.unit.getByID(id) != unit)
                    throw new AssertionError(name+" expected "+kind+"#"+id+" actual "+unit.type.id+"#"+unit.id);
            }
            if (in.read() != -1) throw new AssertionError("extra collision data");
        }
        if (save) SaveIO.write(new arc.files.Fi(dir.resolve("duplicates-official.msav").toFile()));
    }

    static void allocation(Path dir) throws Exception {
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("allocation.bin"))))) {
            for (int i = 0; i < 5; i++) {
                String name = "allocation-" + i;
                CheckWorldSave.load(dir.resolve(name + ".msav"));
                if (Groups.unit.size() != 6) throw new AssertionError(name + " count " + Groups.unit.size());
                for (var unit : Groups.unit.copy()) {
                    int kind = in.readShort(), id = in.readInt();
                    if (unit.id != id || unit.type.id != kind || Groups.unit.getByID(id) != unit)
                        throw new AssertionError(name + " expected " + kind + "#" + id + " actual " + unit.type.id + "#" + unit.id);
                }
                var oct = mindustry.content.UnitTypes.oct.create(mindustry.game.Team.sharded);
                int expected = in.readInt();
                if (oct.id != expected)
                    throw new AssertionError(name + " next Rust=" + expected + " official=" + oct.id);
                SaveIO.write(new arc.files.Fi(dir.resolve(name + "-official.msav").toFile()));
                oct.set(480f, 480f);
                Time.delta = 1f;
                for (int t = 1; t <= 420; t++) {
                    Time.time = t;
                    oct.wobble();
                    CheckTerrain.equal(name + " Oct x at " + t, in.readFloat(), oct.x);
                    CheckTerrain.equal(name + " Oct y at " + t, in.readFloat(), oct.y);
                }
            }
            if (in.read() != -1) throw new AssertionError("trailing allocation data");
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        var dir=Path.of(args[0]);
        CheckWorldSave.setup(dir);
        Vars.mods=new mindustry.mod.Mods();
        Vars.collisions=new EntityCollisions();
        verify(dir,"motion.msav",false);
        verify(dir,"motion-restored.msav",true);
        duplicates(dir,"duplicates.msav",true);
        duplicates(dir,"duplicates-restored.msav",false);
        CheckResumedActivity.verify(dir);
        allocation(dir);
        System.out.println("OK unit resume build="+Version.buildString()+" bodies=65 steps="+steps+" collisions=3 reads=16 allocations=5 wobble=2100");
    }
}
