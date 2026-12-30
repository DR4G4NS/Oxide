import arc.Core;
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

/** Replay individual server orders with the official controllers. The target's
 * trajectory is an input. The steering, target locks and lead are outputs. */
public final class CheckAttackOrders {
    static int routes, ticks, rotations, errors;
    static void trace(DataInputStream in)throws Exception{
        int kind=in.readShort(),id=in.readInt(),floor=in.readShort(),mode=in.readInt();
        int target=in.readInt();
        int[] mounts=new int[in.readInt()];
        for(int i=0;i<mounts.length;i++)mounts[i]=in.readUnsignedByte();
        int duration=in.readInt();
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Vars.indexer=new BlockIndexer();
        Vars.controlPath=new ControlPathfinder();
        for(int j=0;j<112;j++)for(int i=0;i<112;i++)
            Vars.world.tiles.set(i,j,new Tile(i,j,floor,0,0));
        var u=Vars.content.unit(kind).create(Team.sharded);
        u.set(248f,425f);
        u.rotation=137f;
        u.id=id;
        u.add();
        u.updateLastPosition();
        var ai=u.command();
        ai.command(UnitCommand.moveCommand);
        ai.setStance(UnitStance.holdFire);
        Unit foe=null;
        boolean automatic=mode>=4;
        if(mode<2||automatic){
            foe=Vars.content.unit((mode==1||mode==5)?15:0).create(Team.crux);
            foe.set(566f,464f);
            foe.health=1_000_000f;
            foe.id=target;
            foe.add();
            if(automatic){
                if(mode==6||mode==7)ai.setStance(UnitStance.patrol);
                if(mode==5||mode==7||mode==8)ai.setStance(UnitStance.pursueTarget);
                if(mode>=6)ai.commandPosition(new arc.math.geom.Vec2(710f,425f));
            }else ai.commandTarget(foe);
        }else{
            var tile=Vars.world.tile(target);
            tile.setBlock(Vars.content.block(mode==2?216:217),Team.crux,0);
            tile.build.health=1_000_000f;
            Vars.indexer.addIndex(tile);
            ai.commandTarget(tile.build);
        }
        CheckPathfinder.pack();
        // ControlPathfinder throttles destination changes using wall time.
        // Replay its one-second timeout on the same 60 Hz clock as movement.
        var field=ControlPathfinder.class.getDeclaredField("unitRequests");
        field.setAccessible(true);
        @SuppressWarnings("unchecked")
        var requests=(arc.struct.ObjectMap<Unit,Object>)field.get(Vars.controlPath);
        Object previous=null;
        java.lang.reflect.Field stamp=null;
        int since=0;
        routes++;
        boolean reported=false;
        for(int t=1;t<=duration;t++){
            arc.Events.fire(mindustry.game.EventType.Trigger.update);
            Vars.state.updateId++;
            Time.delta=1f;
            Time.update();
            Time.time=1000f+t;
            if(foe!=null){
                foe.set(in.readFloat(),in.readFloat());
                if(t==1)foe.updateLastPosition();
                if(automatic&&t==301)foe.remove();
            }
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            Object request=requests.get(u);
            if(request!=null){
                if(request!=previous){
                    previous=request;
                    since=t-1;
                    stamp=request.getClass().getDeclaredField("lastRecomputeTime");
                    stamp.setAccessible(true);
                }
                stamp.setLong(request,Time.millis()-(t-since>=60 ? 1001L : 0L));
            }
            u.update();
            CheckPathfinder.work();
            ticks++;
            String mismatch=CheckUnitFocus.compare(in,u,t);
            if(automatic){
                int count=in.readUnsignedByte(),idTarget=in.readInt();
                int locked=ai.attackTarget==null?-1:ai.attackTarget.id();
                if(count!=ai.commandQueue.size||idTarget!=locked)
                    mismatch="queue Oxide=("+count+","+idTarget+") JAR=("+ai.commandQueue.size+","+locked+")";
            }
            float[] expected={u.x,u.y,u.vel.x,u.vel.y,u.rotation,u.elevation,
                ai.targetPos==null?-1f:ai.targetPos.x,ai.targetPos==null?-1f:ai.targetPos.y};
            for(int i=0;i<expected.length;i++){
                float actual=in.readFloat();
                if(actual!=expected[i] && mismatch==null)
                    mismatch="value "+i+" Oxide="+actual+" JAR="+expected[i]+" state="+java.util.Arrays.toString(expected);
            }
            for(int index:mounts){
                boolean rotate=in.readBoolean();
                float x=in.readFloat(),y=in.readFloat();
                var m=u.mounts[index];
                if(rotate)rotations++;
                if(mismatch==null && (m.shoot || m.rotate!=rotate || (rotate && (m.aimX!=x||m.aimY!=y))))
                    mismatch="mount "+index+" Oxide=("+rotate+","+x+","+y+") JAR=("+m.rotate+","+m.aimX+","+m.aimY+","+m.shoot+")";
            }
            if(mismatch!=null && !reported){
                System.err.println(u.type+" #"+mode+" t="+t+" "+mismatch);
                errors++;
                reported=true;
            }
        }
        u.remove();
        if(foe!=null){if(foe.isAdded())foe.remove();}
        else Vars.world.build(target).remove();
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(112,112);
        Vars.collisions=new EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-250,-250,1400,1400);
        for(String name:args.length>1?new String[]{args[1]}:new String[]{"pursuit","watch"}){
            routes=ticks=rotations=errors=CheckUnitFocus.samples=0;
            var file=Path.of(args[0],name+"-"+Version.buildString()+".bin");
            try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
                while(in.available()>0)trace(in);
            }
            if(errors>0)throw new AssertionError(errors+" routes differ out of "+routes);
            System.out.println("OK "+name+" build="+Version.buildString()+" routes="+routes+" ticks="+ticks+" rotations="+rotations+" sync="+CheckUnitFocus.samples);
        }
        if (args.length == 1) {
            CheckReacquire.run(args[0]);
            CheckCommandBoost.compare(Path.of(args[0]));
        }
    }
}
