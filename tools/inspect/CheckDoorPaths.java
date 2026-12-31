import arc.Core;
import arc.Events;
import arc.math.geom.Vec2;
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
import mindustry.world.blocks.defense.Door.DoorBuild;

/** Fresh commands after toggling a door on a narrow crossing. Let requests
 * and fields expire between phases, then finish pending cluster edits. */
public final class CheckDoorPaths {
    static int layouts, changes, samples, errors, moving;
    static void update(){
        Events.fire(Trigger.update);
        Vars.state.updateId++;
        Time.delta=1f;
        Time.update();
    }
    static void trace(DataInputStream in)throws Exception{
        var kind=Vars.content.unit(in.readShort());
        var goal=new Vec2(120,in.readFloat());
        int block=in.readShort();
        boolean initial=in.readBoolean();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++){
            boolean water=kind.naval && y==10 && x>=4 && x<=20;
            Vars.world.tiles.set(x,y,new Tile(x,y,water?21:33,0,0));
        }
        var tile=Vars.world.tile(12,10);
        tile.setBlock(Vars.content.block(block),Team.sharded,0);
        var door=(DoorBuild)tile.build;
        door.open=initial;
        CheckPathfinder.pack();
        Vars.controlPath=new ControlPathfinder();
        var unit=kind.create(Team.sharded);
        unit.set(48,80);
        unit.add();
        for(int stage=0;stage<3;stage++){
            if(stage!=0){
                for(int t=0;t<32;t++){
                    update();
                    CheckPathfinder.work();
                }
                door.configured(null,!door.open);
                // A generation-mode world does not post this update itself.
                Vars.pathfinder.updateTile(tile);
                CheckPathfinder.refresh();
                changes++;
            }
            if(door.open!=in.readBoolean())throw new AssertionError("door state "+kind+" stage="+stage);
            for(int t=1;t<=8;t++){
                update();
                var result=Vars.controlPath.getPathPosition(unit,goal,goal);
                boolean move=in.readBoolean(),unreachable=in.readBoolean();
                float x=in.readFloat(),y=in.readFloat();
                int next=in.readInt();
                int blocked=result.next==null?-1:result.next.pos();
                if(move!=result.move||unreachable!=result.unreachable||x!=result.dest.x||y!=result.dest.y||next!=blocked){
                    if(errors++<12)System.err.printf("door %s open=%s stage=%d t=%d goal=%s Rust=(%s,%s,%s,%s,%s) JAR=(%s,%s,%s,%s,%s)%n",
                        kind,door.open,stage,t,goal,move,unreachable,x,y,next,result.move,result.unreachable,result.dest.x,result.dest.y,blocked);
                }
                samples++;
                if(result.move)moving++;
                CheckPathfinder.work();
            }
        }
        unit.remove();
        layouts++;
    }
    static void init()throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Vars.collisions=new mindustry.entities.EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Vars.state.rules.unitCap=1000;
        Groups.resize(-250,-250,820,820);
    }
    public static void main(String[] args)throws Exception{
        init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"channel-"+Version.buildString()+".bin"))))){
            while(in.available()>0)trace(in);
        }
        if(layouts!=48||changes!=96||samples!=1152||errors!=0||moving==0)
            throw new AssertionError("door paths layouts="+layouts+" samples="+samples+" differences="+errors);
        System.out.printf("OK door paths build=%s layouts=%d changes=%d samples=%d moving=%d%n",
            Version.buildString(),layouts,changes,samples,moving);
    }
}
