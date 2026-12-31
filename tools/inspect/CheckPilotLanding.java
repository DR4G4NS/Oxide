import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.game.Team;
import mindustry.gen.*;

/** Replay the player part of the tick independently of async displacement. */
public final class CheckPilotLanding {
    private int runs, ticks, multiple, first, errors;

    private void route(DataInputStream in) throws Exception {
        Groups.init();
        Groups.resize(-250,-250,1700,1700);
        CheckBuilderOrders.arena(0);
        int kind = in.readShort(), mode = in.readUnsignedByte();
        boolean leave = in.readBoolean();
        Player viewer = null;
        if(leave){
            viewer = Player.create();
            viewer.id = 80;
            viewer.add();
        }
        var pilots = new Player[3];
        var units = new Unit[3];
        for(int i=0;i<3;i++){
            var p = pilots[i] = Player.create();
            p.id = in.readInt();
            p.team(Team.sharded);
            p.con = new CheckPlayerMotion.Local();
            p.con.player = p;
            var u = units[i] = Vars.content.unit(kind).create(Team.sharded);
            u.id = in.readInt();
            u.set(in.readFloat(),192f);
            u.elevation = 0.1f;
            u.add();
            p.unit(u);
        }
        for(int i=0;i<3;i++) pilots[in.readUnsignedByte()].add();
        if(leave) viewer.remove();
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        for(int t=0;t<48;t++){
            Time.delta = in.readFloat();
            for(var p : pilots) p.boosting = in.readBoolean();
            Groups.player.update();
            int grounded = 0;
            for(var u : units){
                float expected = in.readFloat();
                if(expected != u.elevation && ++errors <= 8)
                    System.err.println("kind=" + kind + " mode=" + mode + " leave=" + leave +
                        " tick=" + t + " body=" + u.id + " Rust=" + expected + " JAR=" + u.elevation);
                if(u.isGrounded()) grounded++;
            }
            if(grounded>1) multiple++;
            if(t==0 && units[0].elevation==0f) first++;
            ticks++;
        }
        runs++;
    }

    static void compare(Path dir) throws Exception {
        var t = new CheckPilotLanding();
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("pilot-land.bin"))))){
            while(in.available()>0) t.route(in);
        }
        var counts = " runs=" + t.runs + " turns=" + t.ticks + " multiple=" + t.multiple +
            " first=" + t.first + " differences=" + t.errors;
        if(t.runs != 288 || t.ticks != 13824 || t.multiple != 4748 || t.first != 56 || t.errors != 0)
            throw new AssertionError("landings" + counts);
        System.out.println("OK landings" + counts);
    }

    public static void main(String[] args) throws Exception {
        CheckBuilderOrders.setup();
        compare(Path.of(args[0]));
    }
}
