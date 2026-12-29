import arc.Core;
import arc.Events;
import arc.math.geom.Vec2;
import arc.struct.ObjectMap;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.ControlPathfinder;
import mindustry.core.Version;
import mindustry.game.EventType.Trigger;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Retarget through a solid barrier. Freeze the wall-clock timeout to the
 * same 60 Hz timeline, with one completed worker update between requests. */
public final class CheckRedirects {
    static int errors, samples, routes, moving, changed;
    static void trace(DataInputStream in)throws Exception{
        int kind=in.readShort(),floor=in.readShort(),scenario=in.readInt();
        for(int i=0;i<40;i++)for(int j=0;j<40;j++)Vars.world.tiles.set(i,j,new Tile(i,j,floor,0,0));
        int count=in.readInt();
        for(int i=0;i<count;i++)Vars.world.tile(in.readInt()).setBlock(Vars.content.block(216),Team.sharded,0);
        CheckPathfinder.pack();
        Vars.controlPath=new ControlPathfinder();
        Unit unit=Vars.content.unit(kind).create(Team.sharded);
        unit.set(64,152);
        unit.add();
        var field=ControlPathfinder.class.getDeclaredField("unitRequests");
        field.setAccessible(true);
        @SuppressWarnings("unchecked")
        var requests=(ObjectMap<Unit,Object>)field.get(Vars.controlPath);
        int selected=0;
        for(int tick=1;tick<=134;tick++){
            Events.fire(Trigger.update);
            Vars.state.updateId++;
            Time.delta=1f;
            Time.update();
            Time.time=1000f+tick;
            unit.set(in.readFloat(),in.readFloat());
            var goal=new Vec2(in.readFloat(),in.readFloat());
            var main=new Vec2(in.readFloat(),in.readFloat());
            Object pending=requests.get(unit);
            if(pending!=null){
                var stamp=pending.getClass().getDeclaredField("lastRecomputeTime");
                stamp.setAccessible(true);
                stamp.setLong(pending,Time.millis()-(tick-selected>=60?1001L:0L));
            }
            var result=Vars.controlPath.getPathPosition(unit,goal,main);
            if(requests.get(unit)!=pending){selected=tick;changed++;}
            boolean move=in.readBoolean(),unreachable=in.readBoolean();
            float x=in.readFloat(),y=in.readFloat();
            int next=in.readInt();
            int tile=result.next==null?-1:result.next.pos();
            if(result.move!=move||result.unreachable!=unreachable||result.dest.x!=x||result.dest.y!=y||tile!=next){
                if(errors++<20)System.err.printf("redirect %s case=%s tick=%s goal=%s Rust=(%s,%s,%s,%s,%s) JAR=(%s,%s,%s,%s,%s)%n",
                    unit.type,scenario,tick,main,move,unreachable,x,y,next,result.move,result.unreachable,result.dest.x,result.dest.y,tile);
            }
            if(result.move)moving++;
            samples++;
            CheckPathfinder.work();
        }
        unit.remove();
        routes++;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Vars.collisions=new mindustry.entities.EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Vars.state.rules.unitCap=1000;
        Groups.resize(-250,-250,820,820);
        var path=Path.of(args[0],"redirect-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            while(in.available()>0)trace(in);
        }
        if(errors>0||routes!=48||samples!=6432||moving==0||changed<100)
            throw new AssertionError("redirection differences="+errors+" routes="+routes+" moving="+moving+" requests="+changed);
        System.out.printf("OK redirects build=%s routes=%d samples=%d moving=%d requests=%d%n",
            Version.buildString(),routes,samples,moving,changed);
    }
}
