import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Administration.Config;

/** Observe the server's remote player and controlled body in their actual update order. */
public final class CheckPilotLift {
    private static final class Step extends Logic {
        void advance(){ updateEntities(); }
    }

    private final Step step = new Step();
    private final Map<String,Integer> differences = new TreeMap<>();
    private int ticks, packets, airborne, shooting, mounts, shots;
    private int kind, tick;
    private boolean editor, obstacle;

    private void check(String key, float rust, float jar){
        if(rust == jar) return;
        var field = kind + "/" + editor + "/" + obstacle + "/" + key;
        if(differences.merge(field, 1, Integer::sum) == 1){
            System.err.println(field + " tick=" + tick + " Rust=" + rust + " JAR=" + jar);
        }
    }

    private void route(DataInputStream in) throws Exception {
        kind = in.readShort();
        int id = in.readInt();
        editor = in.readBoolean();
        obstacle = in.readBoolean();
        Groups.init();
        Groups.resize(-250,-250,1700,1700);
        Time.clear();
        Time.time = 0f;
        Time.setInternalTime(0);
        var core = CheckBuilderOrders.arena(0);
        core.storageCapacity = core.block.itemCapacity;
        if(obstacle) Vars.world.tile(65,56).setBlock(mindustry.content.Blocks.copperWall, Team.sharded, 0);
        Vars.state.rules.editor = editor;
        Vars.state.rules.canGameOver = false;
        Vars.state.set(GameState.State.playing);
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        var p = Player.create();
        p.id = 7;
        p.name = "remote";
        p.team(Team.sharded);
        p.con = new CheckPlayerMotion.Local();
        p.con.player = p;
        p.add();
        var u = Vars.content.unit(kind).create(Team.sharded);
        u.id = id;
        u.set(480f,445f);
        u.rotation = 0f;
        u.elevation = 0f;
        u.add();
        u.updateLastPosition();
        p.unit(u);
        Vars.state.teams.updateTeamStats();
        arc.math.Mathf.rand.setSeed(1935);
        for(tick = 0; tick < 384; tick++){
            Time.delta = in.readFloat();
            if(in.readBoolean()){
                p.con.lastReceivedClientTime = Time.millis() - 50;
                float x = in.readFloat();
                NetServer.clientSnapshot(p,tick+1,id,false,x,445f,x+102f,445f,0,0,0,0,null,
                    in.readBoolean(),in.readBoolean(),false,false,null,0,null,0,0,0,0);
                if(p.con.lastReceivedClientSnapshot != tick+1)
                    throw new AssertionError("ignored packet " + tick);
                u.snapSync();
                packets++;
            }
            Time.update();
            Vars.state.updateId++;
            step.advance();
            if(!u.isRemote() || u.dead || p.unit() != u)
                throw new AssertionError("lost pilot " + tick);
            check("boost", in.readBoolean() ? 1 : 0, p.boosting ? 1 : 0);
            check("trigger", in.readBoolean() ? 1 : 0, p.shooting ? 1 : 0);
            check("height",in.readFloat(),u.elevation);
            check("x",in.readFloat(),u.x);
            check("y",in.readFloat(),u.y);
            if(u.isFlying()) airborne++;
            if(p.shooting) shooting++;
            if(in.readUnsignedByte() != u.mounts.length) throw new AssertionError("mounts");
            for(var m : u.mounts){
                check("warmup",in.readFloat(),m.warmup);
                check("reload",in.readFloat(),m.reload);
                check("shots",in.readInt(),m.totalShots);
                mounts++;
                if(tick == 383) shots += m.totalShots;
            }
            ticks++;
        }
    }

    static void compare(Path dir) throws Exception {
        var t = new CheckPilotLift();
        Vars.logic = t.step;
        Path file = dir.resolve("pilot-lift-" + Version.buildString() + ".bin");
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
            while(in.available() > 0) t.route(in);
        }
        var counts = " turns=" + t.ticks + " packets=" + t.packets + " airborne=" + t.airborne +
            " shooting=" + t.shooting + " mounts=" + t.mounts + " shots=" + t.shots;
        if(t.ticks != 6144 || t.packets != 2592 || t.airborne != 4251 || t.shooting != 1293 ||
            t.mounts != 13824 || t.shots != 137 || !t.differences.isEmpty())
            throw new AssertionError("pilot lift" + counts + " " + t.differences);
        System.out.println("OK pilot lift" + counts);
    }

    public static void main(String[] args) throws Exception {
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        Vars.netServer = new NetServer();
        Config.strict.set(false);
        compare(Path.of(args[0]));
    }
}
