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

/** Compare commanded units traversing non-direct routes. Advance the path
 * worker once between steps so the comparison is independent of host load. */
public final class CheckOrderFlow {
    static int finished, routes, ticks, errors, retained;
    static boolean logic;
    static void trace(DataInputStream in)throws Exception{
        int kind=in.readShort(),id=in.readInt(),floor=in.readShort(),scenario=in.readInt();
        float x=in.readFloat(),y=in.readFloat();
        Vec2 dest=new Vec2(in.readFloat(),in.readFloat());
        for(int j=0;j<40;j++)for(int i=0;i<40;i++)
            Vars.world.tiles.set(i,j,new Tile(i,j,floor,0,0));
        int walls=in.readInt();
        for(int i=0;i<walls;i++)Vars.world.tile(in.readInt()).setBlock(Vars.content.block(216),Team.sharded,0);
        if(logic)Vars.world.tile(1,1).setBlock(mindustry.content.Blocks.microProcessor,Team.sharded,0);
        CheckPathfinder.pack();
        Vars.controlPath=new ControlPathfinder();
        var u=Vars.content.unit(kind).create(Team.sharded);
        u.set(x,y);
        u.id=id;
        u.rotation=137f;
        u.add();
        var ai=u.command();
        if(logic){
            var control=new mindustry.ai.types.LogicAI();
            control.controller=Vars.world.build(1,1);
            control.control=mindustry.logic.LUnitControl.pathfind;
            control.moveX=dest.x;
            control.moveY=dest.y;
            u.controller(control);
        }else{
            ai.command(UnitCommand.moveCommand);
            ai.commandPosition(dest);
        }
        int duration=in.readInt();
        routes++;
        ticks+=duration;
        for(int i=1;i<=duration;i++){
            arc.Events.fire(mindustry.game.EventType.Trigger.update);
            Vars.state.updateId++;
            Time.delta=1f;
            Time.update();
            Time.time=1000f+i;
            u.update();
            CheckPathfinder.work();
            String key=u.type+" #"+scenario+" t="+i;
            float rx=in.readFloat(),ry=in.readFloat(),rvx=in.readFloat(),rvy=in.readFloat(),rot=in.readFloat();
            boolean done=in.readBoolean();
            if(rx!=u.x||ry!=u.y||rvx!=u.vel.x||rvy!=u.vel.y||rot!=u.rotation||done!=(!logic && ai.targetPos==null)){
                System.err.println(key+" pos=("+u.x+","+u.y+") Oxide=("+rx+","+ry+","+rvx+","+rvy+","+rot+","+done+") JAR=("+u.x+","+u.y+","+u.vel.x+","+u.vel.y+","+u.rotation+","+(ai.targetPos==null)+")");
                u.remove();
                errors++;
                in.skipNBytes((duration-i)*21L);
                return;
            }
        }
        if(logic){
            if(!(u.controller() instanceof mindustry.ai.types.LogicAI control)
                || control.moveX!=dest.x || control.moveY!=dest.y
                || control.control!=mindustry.logic.LUnitControl.pathfind)
                throw new AssertionError("lost the logic destination");
            retained++;
        }else if(ai.targetPos==null)finished++;
        u.remove();
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Vars.collisions=new EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Vars.state.rules.unitCap=1000;
        Groups.resize(-250,-250,820,820);
        for(boolean pathfind:new boolean[]{false,true}){
            logic=pathfind;
            var file=Path.of(args[0],logic?"logic-routes.bin":"flow-routes.bin");
            try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
                while(in.available()>0)trace(in);
            }
        }
        if(errors>0)throw new AssertionError(errors+" routes differ out of "+routes);
        System.out.println("OK control flow build="+Version.buildString()+" routes="+routes+" ticks="+ticks+" completed="+finished+" retained="+retained);
    }
}
