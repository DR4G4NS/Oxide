import java.util.*;
import mindustry.Vars;
import mindustry.gen.Groups;
import mindustry.gen.Unit;
import mindustry.world.blocks.defense.ForceProjector.ForceBuild;
import mindustry.world.blocks.payloads.UnitPayload;

/** State that can be dropped when a native map passes through a JSON
 * checkpoint. Capture this separately from the map's placement data. */
final class CheckCheckpoint {
    record Cargo(int type, int team, float health) {}
    record Status(int type, int team, float x, float y, int effect, float duration) {}
    final Map<Integer, Cargo> carried = new TreeMap<>();
    final Map<Status, Integer> active = new HashMap<>();
    final Map<Integer, Float> shields = new TreeMap<>();

    CheckCheckpoint() {
        for (var t : Vars.world.tiles) {
            if (t.build == null || !t.isCenter()) continue;
            if (t.build instanceof ForceBuild b) shields.put(t.pos(), b.buildup);
            if (t.build.getPayload() instanceof UnitPayload p) {
                Unit u = p.unit;
                carried.put(t.pos(), new Cargo(u.type.id, u.team.id, u.health));
            }
        }
        for (var u : Groups.unit) {
            for (var effect : Vars.content.statusEffects()) {
                float duration = u.getDuration(effect);
                if (duration != 0f)
                    active.merge(new Status(u.type.id, u.team.id, u.x, u.y, effect.id, duration), 1, Integer::sum);
            }
        }
    }

    void compare(String pass) {
        var next = new CheckCheckpoint();
        CheckCatalog.rule(pass, "force-buildup", shields, next.shields);
        CheckCatalog.rule(pass, "unit-payload", carried, next.carried);
        CheckCatalog.rule(pass, "status-duration", active, next.active);
    }

    static boolean required(String name) {
        return System.getenv("OXIDE_EXHAUSTIVE_CHECKPOINTS") != null
            || name.equals("maps/serpulo/cruxscape.msav")
            || name.equals("maps/serpulo/hidden/92.msav")
            || name.equals("maps/serpulo/hidden/242.msav")
            || name.equals("maps/serpulo/hidden/263.msav");
    }
}
