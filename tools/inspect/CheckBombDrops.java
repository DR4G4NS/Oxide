import arc.util.Time;
import java.io.*;
import java.lang.reflect.Field;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.core.Version;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;

/** A processor can aim away from the unit or building directly beneath
 * the aircraft. Compare the secondary target, both triggers and real shots. */
public final class CheckBombDrops {
    private final DataInputStream in;
    private final Field target;
    private final Map<String,Integer> errors = new TreeMap<>();
    private int kind, body, block, step, turns, units, buildings, drops, shots;

    private CheckBombDrops(DataInputStream in) throws Exception {
        this.in = in;
        target = AIController.class.getDeclaredField("bomberTarget");
        target.setAccessible(true);
    }

    private void check(String key, float rust, float jar){
        if(Math.abs(rust - jar) <= 0.0005f) return;
        if(errors.merge(key, 1, Integer::sum) == 1)
            System.err.println("kind=" + kind + " body=" + body + " block=" + block +
                " step=" + step + " " + key + " Rust=" + rust + " JAR=" + jar);
    }

    private void fly() throws Exception {
        // Expiring a live bomb can schedule damage for the next scene.
        // These traces end at launch. Discard the remaining flights first.
        Groups.bullet.clear();
        Groups.updatePooling();
        Time.clear();
        Time.delta = 1f;
        kind = in.readShort();
        body = in.readShort();
        block = in.readShort();
        int mode = in.readShort();
        var tile = Vars.world.tile(22,10);
        tile.setBlock(Vars.content.block(block), Team.crux, 0);
        Vars.indexer.addIndex(tile);
        var exec = CheckLogicOrders.executor(kind);
        var bomber = (Unit)exec.unit.obj();
        bomber.rotation = 0f;
        var foe = Vars.content.unit(body).create(Team.crux);
        foe.set(234f,229f);
        foe.add();
        for(step = 0; step < 64; step++){
            Time.delta = in.readFloat();
            Time.update();
            if(mode == 5 && (step == 54 || step == 56)){
                Vars.indexer.removeIndex(tile);
                tile.setAir();
                tile.setBlock(Vars.content.block(block), step == 54 ? Team.sharded : Team.crux, 0);
                Vars.indexer.addIndex(tile);
            }
            if(tile.build == null || tile.block().id != block)
                throw new AssertionError("building changed between shots");
            bomber.set(in.readFloat(), 80f);
            bomber.vel.set(in.readFloat(), 0f);
            float dx = in.readFloat();
            foe.set(in.readFloat(), in.readFloat());
            foe.elevation = in.readFloat();
            float x = in.readFloat(), y = in.readFloat();
            foe.team = Team.get(in.readUnsignedByte());
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            // Test the completed movement step independently of velocity.
            bomber.deltaX = dx;
            bomber.deltaY = 0f;
            foe.deltaX = foe.deltaY = 0f;
            boolean shoot = in.readBoolean();
            boolean clear = in.readBoolean();
            var zero = CheckLogicControl.num(0);
            var fire = CheckLogicControl.num(shoot ? 1 : 0);
            if(clear || mode == 4)
                new LExecutor.UnitControlI(LUnitControl.targetp, CheckLogicControl.obj(clear ? null : foe),
                    fire, zero, zero, zero).run(exec);
            else
                new LExecutor.UnitControlI(LUnitControl.target, CheckLogicControl.num(x/8f),
                    CheckLogicControl.num(y/8f), fire, zero, zero).run(exec);
            var ai = (LogicAI)bomber.controller();
            ai.updateWeapons();
            if(ai.shoot && bomber.type.omniMovement) ai.updateMovement();
            for(var m : bomber.mounts) m.weapon.update(bomber, m);
            for(var key : new LAccess[]{LAccess.shooting, LAccess.shootX, LAccess.shootY})
                check(key.toString(),in.readFloat(),(float)bomber.sense(key));
            Object selected = target.get(ai);
            int pick = selected == null ? 0 : selected == foe ? 1 : selected == tile.build ? 2 : -1;
            if(pick == 1) units++;
            if(pick == 2) buildings++;
            check("under", in.readUnsignedByte(), pick);
            check("mounts", in.readUnsignedByte(), bomber.mounts.length);
            for(var m : bomber.mounts){
                check("rotate", in.readBoolean() ? 1 : 0, m.rotate ? 1 : 0);
                check("shoot", in.readBoolean() ? 1 : 0, m.shoot ? 1 : 0);
                check("aimX", in.readFloat(), m.aimX);
                check("aimY", in.readFloat(), m.aimY);
                check("warmup", in.readFloat(), m.warmup);
                check("reload", in.readFloat(), m.reload);
                check("shots", in.readInt(), m.totalShots);
                if(m.shoot && !shoot) drops++;
                if(step == 63) shots += m.totalShots;
            }
            turns++;
        }
        bomber.remove();
        foe.remove();
        Vars.indexer.removeIndex(tile);
        tile.setAir();
    }

    static void compare(Path dir) throws Exception {
        Vars.collisions = new mindustry.entities.EntityCollisions();
        arc.Core.audio = new arc.mock.MockAudio();
        arc.Core.camera = new arc.graphics.Camera();
        arc.Core.graphics = new arc.mock.MockGraphics();
        Groups.resize(-250, -250, 800, 800);
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("logic-bombers-" + Version.buildString() + ".bin"))))){
            var t = new CheckBombDrops(in);
            while(in.available() > 0) t.fly();
            String counts = " turns=" + t.turns + " units=" + t.units + " buildings=" + t.buildings +
                " automatic=" + t.drops + " shots=" + t.shots;
            if(t.turns != 4608 || t.units != 2220 || t.buildings != 564 || t.drops != 1992 ||
                t.shots != 180 || !t.errors.isEmpty())
                throw new AssertionError("bombers" + counts + " differences=" + t.errors);
            System.out.println("OK bombers" + counts);
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicOrders.init();
        compare(Path.of(args[0]));
    }
}
