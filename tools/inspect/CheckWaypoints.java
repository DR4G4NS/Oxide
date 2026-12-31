import arc.Core;
import arc.math.geom.Vec2;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Exercise the official CommandAI on chained routes per type. */
public final class CheckWaypoints {
    static int lastFloor = -1;
    static int completed, ticks;

    static void trace(DataInputStream in, int building) throws Exception {
        boolean boost=in.readBoolean();
        int kind = in.readShort(), id = in.readInt(), floor = in.readShort();
        if(floor != lastFloor) {
            for(int y=0;y<40;y++)for(int x=0;x<40;x++)
                Vars.world.tiles.set(x,y,new Tile(x,y,floor,0,0));
            CheckPathfinder.pack();
            lastFloor = floor;
        }
        var site = Vars.world.tile(26, 20);
        if (building != 0) site.setBlock(Vars.content.block(building), Team.sharded, 0);
        Time.time=1000f;
        var u=Vars.content.unit(kind).create(Team.sharded);
        u.set(160f,160f);
        u.id=id;
        u.rotation=in.readFloat();
        int duration=in.readInt();
        ticks+=duration;
        var ai=u.command();
        ai.command(UnitCommand.moveCommand);
        if(boost){u.elevation=1f; ai.setStance(UnitStance.boost);}
        ai.commandPosition(new Vec2(in.readFloat(),in.readFloat()));
        for(int i=0;i<2;i++)ai.commandQueue.add(new Vec2(in.readFloat(),in.readFloat()));
        float clock=1000f;
        for(int tick=1;tick<=duration;tick++){
            Time.delta=in.readFloat();
            clock+=Time.delta;
            Time.update();
            Time.time=clock;
            u.update();
            String key=u.type+" id="+id+" tick="+tick;
            CheckTerrain.equal(key+" x",in.readFloat(),u.x);
            CheckTerrain.equal(key+" y",in.readFloat(),u.y);
            CheckTerrain.equal(key+" vx",in.readFloat(),u.vel.x);
            CheckTerrain.equal(key+" vy",in.readFloat(),u.vel.y);
            CheckTerrain.equal(key+" rotation",in.readFloat(),u.rotation);
            CheckTerrain.equal(key+" remaining",in.readInt(),ai.commandQueue.size+(ai.targetPos==null?0:1));
        }
        if(ai.targetPos==null)completed++;
        if (building != 0) site.remove();
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Vars.collisions=new EntityCollisions();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Vars.state.rules.unitCap=1000;
        Groups.resize(-250,-250,820,820);

        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"waypoints.bin"))))){
            while(in.available()>0)trace(in, 0);
        }
        int basicTicks = ticks, basicFinished = completed, routes = 0;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0], "building-waypoints.bin"))))) {
            while (in.available() > 0) {
                trace(in, in.readShort());
                routes++;
            }
        }
        System.out.println("OK command routes build="+Version.buildString()+" ticks="+basicTicks+" completed="+basicFinished
            +" buildingRoutes="+routes+" buildingTicks="+(ticks-basicTicks));
    }
}
