import arc.Core;
import arc.mock.MockFiles;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.content.Blocks;
import mindustry.entities.EntityCollisions;
import mindustry.gen.*;
import mindustry.logic.*;

/** Weapons of a killed aircraft and a still-descending aircraft loaded from MSAV. */
final class CheckFallingGuns {
    private int kind, mode, tick, cases, samples, firing, mounts, shots, spawned;
    private final Map<String, Integer> differences = new LinkedHashMap<>();

    private void check(String name, double rust, double jar) {
        if(rust == jar) return;
        if(differences.merge(name, 1, Integer::sum) <= 2)
            System.err.println(kind + "/" + mode + " tick=" + tick + " " + name + " rust=" + rust + " jar=" + jar);
    }

    @FunctionalInterface
    interface Compare {
        void check(String field, double rust, double jar);
    }

    static void launches(DataInputStream in, Compare trace) throws IOException {
        int n = in.readInt();
        trace.check("created", n, Groups.bullet.size());
        for(int index = in.readInt(); index < n; index++){
            if(index >= Groups.bullet.size()){
                in.skipNBytes(30);
                continue;
            }
            var b = Groups.bullet.index(index);
            trace.check("bullet", in.readShort(), b.type.id);
            trace.check("owner", in.readInt(), b.owner instanceof Unit pilot ? pilot.id : -1);
            trace.check("damage", in.readFloat(), b.damage);
            trace.check("lifetime", in.readFloat(), b.lifetime);
            trace.check("startX", in.readFloat(), b.x);
            trace.check("startY", in.readFloat(), b.y);
            trace.check("velocityX", in.readFloat(), b.vel.x);
            trace.check("velocityY", in.readFloat(), b.vel.y);
        }
    }

    private void scenario(DataInputStream in, Path dir) throws Exception {
        kind = in.readShort();
        mode = in.readUnsignedByte();
        int id = in.readInt();
        Time.clear();
        Time.time = 0;
        Time.delta = 1;
        CheckWorldSave.load(dir.resolve("guns-" + kind + "-" + mode + ".msav"));
        Unit u = Groups.unit.getByID(id);
        var tile = Vars.world.tile(14, 14);
        var site = tile.build;
        if(site == null || site.block != Blocks.microProcessor || u == null ||
            (u.health > 0) != (mode != 1)) throw new AssertionError("descent setup");
        // Like CheckMissileTurns, give both hosts the same starting ID.
        // The only existing units in each save are the aircraft and a Dagger.
        var ids = mindustry.entities.EntityGroup.class.getDeclaredField("lastId");
        ids.setAccessible(true);
        int next = 0;
        for(var body : Groups.unit) next = Math.max(next, body.id + 1);
        ids.setInt(null, next);
        if(mode == 4){
            u.set(80f, 48f);
            u.vel.set(0f, 4f);
        }
        u.updateLastPosition();
        if(mode == 2 || mode == 4){
            u.aim(80, mode == 4 ? 310 : 240);
            u.controlWeapons(true, true);
        }
        if(mode == 4) for(var m : u.mounts) m.reload = 47f;
        if(mode != 1 && mode != 3) u.killed();
        arc.math.Mathf.rand.setSeed(1620 + kind);
        int before = differences.values().stream().mapToInt(Integer::intValue).sum();
        int landing = mode == 3 ? 50 : 49;
        for(tick = 0; tick <= landing; tick++){
            if(tick == 39) tile.setAir();
            Vars.state.updateId++;
            Time.time = 1000 + tick;
            Vars.state.teams.updateTeamStats();
            if(tick > 0){
                Groups.unit.updatePhysics();
                Time.update();
                Time.time = 1000 + tick;
                u.update();
                if(mode == 3 && tick == 1) u.killed();
            }
            if(u.isAdded() != (tick < landing)) throw new AssertionError(kind + " landing " + tick);
            if(!u.isAdded()){
                check("impact", in.readInt(), Groups.bullet.size());
                if(mode == 4){
                    var fresh = u.type.create(u.team);
                    fresh.id = id;
                    fresh.set(80f, 160f);
                    fresh.add();
                }
                for(int j = 0; j < 30; j++) Time.update();
                check("retired", in.readInt(), Groups.bullet.size());
                check("retired missiles", in.readInt(), Groups.unit.size());
                break;
            }
            var code = in.readUTF();
            if(!code.isEmpty()){
                var e = new LExecutor();
                e.team = site.team;
                e.load(LAssembler.assemble(code, false));
                e.thisv.setconst(site);
                e.optionalVar("plane").setobj(u);
                if(e.instructions.length != 2) throw new AssertionError(code);
                e.runOnce();
                e.runOnce();
                check("bound", in.readInt(), e.unit.obj() instanceof Unit unit ? unit.id : -1);
            }
            check("logic", in.readBoolean() ? 1 : 0, u.controller() instanceof LogicAI ? 1 : 0);
            check("shoot", in.readBoolean() ? 1 : 0, u.isShooting ? 1 : 0);
            check("x", in.readFloat(), u.x);
            check("y", in.readFloat(), u.y);
            check("vx", in.readFloat(), u.vel.x);
            check("vy", in.readFloat(), u.vel.y);
            check("angle", in.readFloat(), u.rotation);
            check("aimX", in.readFloat(), u.aimX);
            check("aimY", in.readFloat(), u.aimY);
            if(in.readUnsignedByte() != u.mounts.length) throw new AssertionError(kind + " mounts");
            if(u.isShooting) firing++;
            for(var m : u.mounts){
                check("trigger", in.readBoolean() ? 1 : 0, m.shoot ? 1 : 0);
                check("rotate", in.readBoolean() ? 1 : 0, m.rotate ? 1 : 0);
                check("mountX", in.readFloat(), m.aimX);
                check("mountY", in.readFloat(), m.aimY);
                check("rotation", in.readFloat(), m.rotation);
                check("warmup", in.readFloat(), m.warmup);
                check("reload", in.readFloat(), m.reload);
                check("shots", in.readInt(), m.totalShots);
                mounts++;
                if(tick + 1 == landing) shots += m.totalShots;
            }
            launches(in, this::check);
            if(tick + 1 == landing) spawned += Groups.bullet.size();
            CheckFallingSave.context = "guns " + kind + "/" + mode + " tick " + tick;
            var rng = arc.math.Mathf.rand;
            long first = rng.seed0, second = rng.seed1;
            if(in.readLong() != new arc.math.Rand(first, second).nextLong()) check("random", 0, 1);
            int cursor = ids.getInt(null);
            CheckFallingSave.sync(in, true);
            // Allocate the observing copies outside the simulated draw stream.
            rng.setState(first, second);
            ids.setInt(null, cursor);
            samples++;
        }
        int errors = differences.values().stream().mapToInt(Integer::intValue).sum() - before;
        if(errors != 0) System.err.println(kind + "/" + mode + " errors=" + errors);
        cases++;
    }

    void run(Path dir) throws Exception {
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("guns.bin"))))){
            while(in.available() > 0) scenario(in, dir);
        }
        var label = "descent guns cases=" + cases + " samples=" + samples + " firing=" + firing +
            " mounts=" + mounts + " shots=" + shots + " spawned=" + spawned +
            " synced=" + CheckFallingSave.replicated + " commands=" + CheckFallingSave.mounts;
        if(cases != 74 || samples != 3641 || firing != 1932 || mounts != 8023 || shots != 121 ||
            spawned != 108 || CheckFallingSave.replicated != 7377 || CheckFallingSave.mounts != 7987 ||
            !differences.isEmpty()) throw new AssertionError(label + " " + differences);
        System.out.println("OK " + label);
    }

    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]);
        mindustry.core.Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods = new mindustry.mod.Mods();
        Vars.collisions = new EntityCollisions();
        Core.files = new MockFiles();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        new CheckFallingGuns().run(dir);
    }
}
