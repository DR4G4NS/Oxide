import arc.Core;
import arc.math.geom.Vec2;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.ai.types.CommandAI;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.input.InputHandler;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.BuildPayload;

/** Exercise order reception and the next four controller turns. Keep the
 * fallback point distinct from both the player and the building. */
final class CheckOrderTargets {
    int cases, samples, active, queued, differences, reported;
    String label;
    boolean failed;
    java.lang.reflect.Method finish;

    void compare(String field, double rust, double official) {
        if (rust == official) return;
        differences++;
        if (!failed && ++reported <= 32)
            System.err.println(label + " " + field + " Oxide=" + rust + " JAR=" + official);
        failed = true;
    }

    void target(int tag, int id, Object current) {
        int kind = current instanceof Building ? 1 : current instanceof Unit ? 2 : 0;
        int key = current instanceof Building b ? b.pos() : current instanceof Unit u ? u.id : -1;
        compare("kind", tag, kind);
        compare("id", id, key);
    }

    void check(DataInputStream in, CommandAI ai, int t) throws IOException {
        int tag = in.readUnsignedByte();
        target(tag, in.readInt(), ai.attackTarget);
        if (ai.attackTarget != null) active++;
        int count = in.readUnsignedByte();
        compare("queue", count, ai.commandQueue.size);
        queued += ai.commandQueue.size;
        for (int i = 0; i < count; i++) {
            Object current = i < ai.commandQueue.size ? ai.commandQueue.get(i) : null;
            int next = in.readUnsignedByte();
            target(next, in.readInt(), current);
            if (next == 0) {
                compare("queued x", in.readFloat(), current instanceof Vec2 v ? v.x : -1f);
                compare("queued y", in.readFloat(), current instanceof Vec2 v ? v.y : -1f);
            }
        }
        // commandTarget computes its first position during defaultBehavior.
        if (t != 0 || tag == 0) {
            compare("x", in.readFloat(), ai.targetPos == null ? -1f : ai.targetPos.x);
            compare("y", in.readFloat(), ai.targetPos == null ? -1f : ai.targetPos.y);
        }
        samples++;
    }

    void cargo(Unit ship) {
        ((Payloadc)ship).addPayload(new BuildPayload(Vars.content.block(216), ship.team));
    }

    void trace(DataInputStream in, Player commander) throws Exception {
        int kind = in.readShort(), type = in.readShort(), mode = in.readUnsignedByte();
        boolean queue = in.readBoolean();
        int actor = in.readInt(), id = in.readInt(), floor = in.readShort();
        Vars.state = new GameState();
        Vars.state.rules.unitCap = 1000;
        Groups.init();
        Groups.resize(-250, -250, 820, 820);
        Vars.indexer = new BlockIndexer();
        Vars.controlPath = new ControlPathfinder();
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        for (int j = 0; j < 40; j++) for (int i = 0; i < 40; i++)
            Vars.world.tiles.set(i, j, new Tile(i, j, floor, 0, 0));
        var unit = Vars.content.unit(kind).create(Team.sharded);
        unit.id = actor;
        unit.set(64f, 56f);
        unit.add();
        unit.updateLastPosition();
        var ai = unit.command();
        ai.command(UnitCommand.moveCommand);
        ai.setStance(UnitStance.holdFire);
        Team side = mode == 1 ? Team.sharded : Team.crux;
        Unit foe = null;
        Building wall = null;
        if (type > 200) {
            var tile = Vars.world.tile(id);
            tile.setBlock(Vars.content.block(type), side, 0);
            wall = tile.build;
            Vars.indexer.addIndex(tile);
        } else {
            foe = Vars.content.unit(type).create(side);
            foe.id = id;
            foe.spawnedByCore = type != 15;
            foe.set(208f, 200f);
            foe.add();
            var pilot = Player.create();
            pilot.team(side);
            pilot.name = "target";
            pilot.unit(foe);
            if (mode == 3 || mode == 5) cargo(foe);
        }
        CheckPathfinder.pack();
        int[] ids = {actor};
        if (queue)
            InputHandler.commandUnits(commander, ids, null, null, new Vec2(96, 266), false, true);
        for (int i = 0; i < (queue ? 2 : 1); i++)
            InputHandler.commandUnits(commander, ids, wall, foe, new Vec2(141, 176), queue, true);
        String at = "actor=" + kind + " target=" + type + " mode=" + mode + " queued=" + queue;
        failed = false;
        label = at + " on command";
        check(in, ai, 0);
        for (int t = 1; t <= 4; t++) {
            label = at + " tick=" + t;
            if (t == 2) {
                if (wall != null && mode >= 2) {
                    var tile = wall.tile;
                    tile.setAir();
                    if (mode >= 3) {
                        tile.setBlock(Vars.content.block(type), side, 0);
                        if (mode == 4)
                            InputHandler.commandUnits(commander, ids, tile.build, null, new Vec2(141, 176), queue, true);
                    }
                } else if (foe != null) {
                    if (mode == 2) {
                        foe.remove();
                    } else {
                        foe.x += 16f;
                        if (type == 15) foe.resetController();
                        if (mode == 3) ((Payloadc)foe).payloads().clear();
                        if (mode == 4) cargo(foe);
                    }
                }
            }
            if (t == 3 && queue) finish.invoke(ai);
            Vars.state.updateId++;
            Time.delta = 1f;
            Time.update();
            Time.time = 1000f + t;
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            unit.update();
            CheckPathfinder.work();
            check(in, ai, t);
        }
        cases++;
    }

    void run(Path folder, Player commander) throws Exception {
        Vars.collisions = new EntityCollisions();
        Core.audio = new arc.mock.MockAudio();
        Core.camera = new arc.graphics.Camera();
        Core.graphics = new arc.mock.MockGraphics();
        finish = CommandAI.class.getDeclaredMethod("finishPath");
        finish.setAccessible(true);
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(folder.resolve("target-orders.bin"))))) {
            while (in.available() > 0) trace(in, commander);
        }
        System.out.println("Order targets cases=" + cases + " samples=" + samples + " active=" + active +
            " queued=" + queued + " differences=" + differences);
        if (differences > 0 || cases != 720 || samples != 3600 || active != 792 || queued != 1002)
            throw new AssertionError("command target comparison failed");
    }
}
