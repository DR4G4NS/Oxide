import arc.Core;
import arc.math.geom.Vec2;
import arc.util.Time;
import arc.util.io.Reads;
import arc.util.io.Writes;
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
import mindustry.io.TypeIO;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.BuildPayload;

/** Exercise order reception and the next four controller turns. Keep the
 * fallback point distinct from both the player and the building. */
final class CheckOrderTargets {
    int cases, samples, active, queued, differences, pending, previousActive, previousQueued;
    final int[] reported = new int[4];
    int sequence, streams, bytes;
    boolean retired;
    String label;
    boolean failed;
    java.lang.reflect.Method finish;

    void compare(String field, double rust, double official) {
        if (rust == official) return;
        differences++;
        if (!failed && ++reported[sequence] <= 9)
            System.err.println(label + " " + field + " Oxide=" + rust + " JAR=" + official);
        failed = true;
    }

    void target(int tag, int id, Object current) {
        int kind = current instanceof Building ? 1 : current instanceof Unit ? 2 : 0;
        int key = current instanceof Building b ? b.pos() : current instanceof Unit u ? u.id : -1;
        compare("kind", tag, kind);
        compare("id", id, key);
    }

    byte[] controller(DataInputStream in, CommandAI ai) throws IOException {
        var official = new ByteArrayOutputStream();
        TypeIO.writeController(Writes.get(new DataOutputStream(official)), ai);
        int length = in.readUnsignedShort();
        byte[] rust = new byte[length];
        in.readFully(rust);
        int mismatch = java.util.Arrays.mismatch(rust, official.toByteArray());
        compare("controller first differing byte", mismatch, -1);
        streams++;
        bytes += official.size();
        return official.toByteArray();
    }

    void transition(DataInputStream in, CommandAI ai) throws IOException {
        byte[] saved = controller(in, ai);
        var source = new DataInputStream(new ByteArrayInputStream(saved));
        var restored = (CommandAI) TypeIO.readController(Reads.get(source), null);
        if (source.read() != -1) throw new AssertionError(label + " trailing controller bytes");
        controller(in, restored);
    }

    void check(DataInputStream in, CommandAI ai) throws IOException {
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
        compare("x", in.readFloat(), ai.targetPos == null ? -1f : ai.targetPos.x);
        compare("y", in.readFloat(), ai.targetPos == null ? -1f : ai.targetPos.y);
        compare("hasCommand", in.readUnsignedByte(), ai.hasCommand() ? 1 : 0);
        compare("isLogicControllable", in.readUnsignedByte(), ai.isLogicControllable() ? 1 : 0);
        if (ai.attackTarget != null && ai.targetPos == null) pending++;
        controller(in, ai);
        if (sequence < 2 && !retired) {
            if (ai.attackTarget != null) previousActive++;
            previousQueued += ai.commandQueue.size;
        }
        samples++;
    }

    void cargo(Unit ship) {
        ((Payloadc)ship).addPayload(new BuildPayload(Vars.content.block(216), ship.team));
    }

    void trace(DataInputStream in, Player commander) throws Exception {
        int kind = in.readShort(), type = in.readShort(), mode = in.readUnsignedByte();
        sequence = in.readUnsignedByte();
        boolean queue = sequence == 1 || sequence == 3;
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
        if (sequence == 1 || sequence == 2)
            InputHandler.commandUnits(commander, ids, null, null, new Vec2(96, 266), false, true);
        for (int i = 0; i < (sequence == 1 ? 2 : 1); i++)
            InputHandler.commandUnits(commander, ids, wall, foe, new Vec2(141, 176), queue, true);
        if (sequence == 3) {
            for (int i = 0; i < 2; i++)
                InputHandler.commandUnits(commander, ids, null, null, new Vec2(170, 240), true, true);
        }
        String at = "actor=" + kind + " target=" + type + " mode=" + mode + " sequence=" + sequence;
        failed = false;
        label = at + " on command";
        retired = wall != null && mode == 5;
        check(in, ai);
        if (retired) {
            var tile = wall.tile;
            tile.setAir();
            label = at + " after removal";
            transition(in, ai);
            tile.setBlock(Vars.content.block(type), side, 0);
            InputHandler.commandUnits(commander, ids, tile.build, null, new Vec2(141, 176), true, true);
            label = at + " after replacement";
            transition(in, ai);
        }
        for (int t = 1; t <= 4; t++) {
            label = at + " tick=" + t;
            if (t == 2) {
                if (wall != null && mode >= 2 && !retired) {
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
            if (t == 3 && sequence == 1) finish.invoke(ai);
            Vars.state.updateId++;
            Time.delta = 1f;
            Time.update();
            Time.time = 1000f + t;
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            unit.update();
            CheckPathfinder.work();
            check(in, ai);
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
            " queued=" + queued + " pending=" + pending + " streams=" + streams + " bytes=" + bytes +
            " differences=" + differences);
        if (differences > 0 || cases != 1512 || samples != 7560 || streams != 7848 ||
                previousActive != 792 || previousQueued != 1002 || active != 2172 ||
                queued != 2496 || pending != 456 || bytes != 136740)
            throw new AssertionError("command target comparison failed");
    }
}
