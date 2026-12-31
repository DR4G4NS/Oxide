import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.ai.types.LogicAI;
import mindustry.gen.Groups;

/** Compare every controller step and track the same bodies across ticks.
 * Each sector runs in a separate JVM, including the process-wide ID counter. */
final class CheckMapFlights {
    private final DataInputStream in;
    private final List<Integer> ids = new ArrayList<>();
    private final boolean octs, stacked;
    private int samples;

    CheckMapFlights(Path path, String map, long seed) throws Exception {
        int initial = switch (map) {
            case "maps/serpulo/hidden/13.msav" -> 24;
            case "maps/serpulo/hidden/16.msav" -> 4;
            case "maps/serpulo/hidden/20.msav" -> 10;
            case "maps/serpulo/hidden/111.msav" -> 44;
            case "maps/serpulo/hidden/246.msav" -> 46;
            case "maps/serpulo/hidden/254.msav" -> 0;
            default -> throw new AssertionError("unknown flight sector " + map);
        };
        octs = map.equals("maps/serpulo/hidden/111.msav");
        stacked = map.equals("maps/serpulo/hidden/254.msav");
        if (stacked) {
            // Fresh maps have no player range or layer seeds in the file.
            // Align the process counter before the first processor spawns.
            mindustry.entities.EntityGroup.checkNextId(2_999_999);
            CheckPhysics.seed(seed + 1);
        }
        for (var u : Groups.unit) ids.add(u.id);
        if (ids.size() != initial) throw new AssertionError(map + " initial units " + ids.size());
        Collections.sort(ids);
        in = new DataInputStream(new ByteArrayInputStream(Files.readAllBytes(path)));
        observe(0);
    }

    private void integer(String label, int rust, int jar) {
        if (rust != jar) throw new AssertionError(label + " Oxide=" + rust + " JAR=" + jar);
    }

    void observe(int step) throws IOException {
        if (stacked && step == 1) {
            for (var u : Groups.unit) if (Math.abs(u.x) < 1 && Math.abs(u.y) < 1) ids.add(u.id);
            integer("aircraft at origin", ids.size(), 6);
            Collections.sort(ids);
        }
        if (octs && step == 2) {
            List<Integer> added = new ArrayList<>();
            for (var u : Groups.unit) if (u.type == mindustry.content.UnitTypes.oct) added.add(u.id);
            if (added.size() != 9) throw new AssertionError("deployed Oct " + added.size());
            Collections.sort(added);
            ids.addAll(added);
        }
        integer("step", in.readInt(), step);
        integer("flight roster at " + step, in.readInt(), ids.size());
        for (int id : ids) {
            var u = Groups.unit.getByID(id);
            if (u == null) throw new AssertionError("missing unit " + id + " at " + step);
            String label = u.type.name + "#" + id + " tick " + step + " ";
            integer(label + "id", in.readInt(), id);
            integer(label + "type", in.readShort(), u.type.id);
            CheckTerrain.equal(label + "x", in.readFloat(), u.x);
            CheckTerrain.equal(label + "y", in.readFloat(), u.y);
            CheckTerrain.equal(label + "vx", in.readFloat(), u.vel.x);
            CheckTerrain.equal(label + "vy", in.readFloat(), u.vel.y);
            CheckTerrain.equal(label + "rotation", in.readFloat(), u.rotation);
            CheckTerrain.equal(label + "mining time", in.readFloat(), u.mineTimer);
            integer(label + "item", in.readShort(), u.stack.item == null ? -1 : u.stack.item.id);
            integer(label + "amount", in.readInt(), u.stack.amount);
            integer(label + "deposit", in.readInt(), u.mineTile == null ? -1 : u.mineTile.pos());
            int proc = u.controller() instanceof LogicAI ai && ai.controller != null ? ai.controller.pos() : -1;
            integer(label + "processor", in.readInt(), proc);
            samples++;
        }
    }

    int finish() throws IOException {
        if (in.read() != -1) throw new AssertionError("extra flight samples");
        return samples;
    }
}
