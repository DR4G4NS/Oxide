import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.StatusEffects;
import mindustry.core.*;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.payloads.BuildPayload;

/** An Erekir builder only exposes a target while carrying freight.
 * Releasing the payload between two searches can cancel a detonation. */
final class CheckMissileCargo {
    static void run(String folder) throws Exception {
        var lock = AIController.class.getDeclaredField("target");
        lock.setAccessible(true);
        var next = mindustry.entities.EntityGroup.class.getDeclaredField("lastId");
        next.setAccessible(true);
        var lightning = mindustry.entities.Lightning.class.getDeclaredField("lastSeed");
        lightning.setAccessible(true);
        int ticks = 0, loads = 0, acquired = 0, impacts = 0, damage = 0, errors = 0;
        var path = Path.of(folder, "builder-lock-" + Version.buildString() + ".bin");
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))) {
            for (int n = 0; n < 168; n++) {
                int kind = in.readShort(), bullet = in.readShort();
                int victim = in.readInt(), id = in.readInt(), armed = in.readUnsignedByte();
                Groups.clear();
                Vars.state = new GameState();
                Vars.indexer = new BlockIndexer();
                Time.clear();
                Time.setInternalTime(240);
                Time.time = 240;
                Time.delta = 1;
                var builder = Vars.content.unit(kind).create(Team.crux);
                builder.id = victim;
                builder.set(130, 128);
                builder.add();
                builder.health = 1000;
                builder.shield = 9;
                builder.updateLastPosition();
                var hold = (Payloadc)builder;
                var cargo = new BuildPayload(Vars.content.block(257), Team.crux);
                Mathf.rand.setSeed(1111);
                lightning.setInt(null, 0);
                next.setInt(null, id);
                Vars.content.bullet(bullet).create(null, Team.sharded, 128, 128, 0);
                Unit missile = Groups.unit.getByID(id);
                missile.apply(StatusEffects.disarmed, 100);
                for (int tick = 1; tick <= 24; tick++) {
                    Time.delta = in.readFloat();
                    boolean loaded = in.readBoolean();
                    hold.payloads().clear();
                    if (loaded) hold.addPayload(cargo);
                    if (builder.targetable(Team.sharded) != loaded)
                        throw new AssertionError("targetable " + kind + " freight=" + loaded);
                    if (tick == armed) missile.unapply(StatusEffects.disarmed);
                    missile.set(128, 128);
                    missile.vel.setZero();
                    missile.updateLastPosition();
                    Time.update();
                    Vars.state.teams.updateTeamStats();
                    Groups.unit.updatePhysics();
                    if (!missile.dead) missile.update();
                    Groups.bullet.updatePhysics();
                    Groups.bullet.update();
                    Groups.bullet.collide();
                    boolean alive = in.readBoolean(), selected = in.readBoolean();
                    float health = in.readFloat(), shield = in.readFloat();
                    Object target = missile.dead ? null : lock.get(missile.controller());
                    if (alive == missile.dead || target != (selected ? builder : null)
                        || health != builder.health || shield != builder.shield) {
                        if (++errors <= 10)
                            System.err.println("builder " + kind + "/" + bullet + "/" + (n % 8)
                                + " tick=" + tick + " cargo=" + loaded + " Rust=" + alive + "/" + selected
                                + "/" + health + "/" + shield + " JAR=" + !missile.dead
                                + "/" + (target != null) + "/" + builder.health + "/" + builder.shield);
                    }
                    ticks++;
                    if (loaded) loads++;
                    if (target != null) acquired++;
                    if (missile.dead) impacts++;
                    if (builder.health < 1000) damage++;
                    if (!alive) break;
                }
            }
            if (in.read() != -1) throw new AssertionError("extra builder lock data");
        }
        Groups.clear();
        String summary = " ticks=" + ticks + " loaded=" + loads + " locks=" + acquired
            + " impacts=" + impacts + " damage=" + damage;
        if (errors != 0 || ticks != 3819 || loads != 2496 || acquired != 75 || impacts != 12 || damage != 12)
            throw new AssertionError(errors + " differing builder checks" + summary);
        System.out.println("OK missile cargo" + summary);
    }
}
