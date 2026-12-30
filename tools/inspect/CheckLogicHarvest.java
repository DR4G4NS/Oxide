import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.content.Blocks;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Groups;
import mindustry.world.Tile;

/** Drive the server mining component through release, replacement and takeover. */
public final class CheckLogicHarvest {
    private final Map<String,Integer> differences = new TreeMap<>();
    private int turns, mining, detached, held;
    private String key;
    private int step;

    private void check(String field, float expected, float actual){
        if(Math.abs(expected - actual) <= .0005f) return;
        if(differences.merge(key + "/" + field, 1, Integer::sum) == 1)
            System.err.println(key + " step=" + step + " " + field + " Rust=" + expected + " JAR=" + actual);
    }

    private void sample(DataInputStream in) throws Exception {
        int kind = in.readShort(), mode = in.readUnsignedByte();
        boolean moving = in.readBoolean();
        key = kind + "/" + mode + "/" + (moving ? 1 : 0);
        CheckMounts.reset();
        Time.time = 0;
        Time.setInternalTime(0);
        var type = Vars.content.unit(kind);
        var host = Vars.world.tile(2,2);
        if(host.build == null) host.setBlock(Blocks.microProcessor, Team.sharded, 0);
        Vars.world.tiles.set(12,13,new Tile(12,13,33,type.mineWalls ? 177 : 167,type.mineWalls ? 92 : 0));
        var u = type.create(Team.sharded);
        u.id = 1380 + kind;
        u.set(96,128);
        u.rotation = 0;
        u.add();
        u.updateLastPosition();
        var exec = CheckLogicControl.executor(u);
        exec.thisv = CheckLogicControl.obj(host.build);
        for(step = 0; step < 80; step++){
            Time.delta = in.readFloat();
            Mathf.rand.setSeed(76L + step);
            if(step == 14){
                if(mode == 0) ((LogicAI)u.controller()).controlTimer = 0;
                if(mode == 2 || mode == 3){
                    var old = host.build;
                    host.setAir();
                    if(mode == 3){
                        host.setBlock(Blocks.microProcessor, Team.sharded, 0);
                        exec.thisv = CheckLogicControl.obj(host.build);
                    }
                    if(old.isValid()) throw new AssertionError("old processor remains valid");
                }
            }
            for(int n = in.readUnsignedByte(); n > 0; n--)
                CheckLogicOrders.issue(exec, in.readUTF());
            Time.update();
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            u.update();
            boolean bound = u.controller() instanceof LogicAI;
            check("bound", in.readBoolean() ? 1 : 0, bound ? 1 : 0);
            check("tile", in.readInt(), u.mineTile == null ? -1 : u.mineTile.pos());
            check("amount", in.readInt(), u.stack.amount);
            if(u.stack.amount > 0 && u.stack.item.id != (type.mineWalls ? 16 : 0))
                throw new AssertionError(key + " item=" + u.stack.item);
            check("progress", in.readFloat(), u.mineTimer);
            check("x", in.readFloat(), u.x);
            check("y", in.readFloat(), u.y);
            check("vx", in.readFloat(), u.vel.x);
            check("vy", in.readFloat(), u.vel.y);
            check("facing", in.readFloat(), u.rotation);
            turns++;
            if(u.mineTile != null){
                mining++;
                if(!bound) detached++;
            }
            held += u.stack.amount;
        }
    }

    static void compare(Path dir) throws Exception {
        var h = new CheckLogicHarvest();
        var path = dir.resolve("logic-harvest-" + Version.buildString() + ".bin");
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            while(in.available() > 0) h.sample(in);
        }
        var result = "harvest turns=" + h.turns + " mining=" + h.mining +
            " detached=" + h.detached + " held=" + h.held;
        if(h.turns != 8800 || h.mining != 5770 || h.detached != 2942 ||
            h.held != 11913 || !h.differences.isEmpty())
            throw new AssertionError(result + " differences=" + h.differences);
        System.out.println("OK " + result);
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicOrders.init();
        CheckControllerTurns.setup();
        compare(Path.of(args[0]));
    }
}
