import arc.Core;
import arc.math.geom.Vec2;
import arc.util.Time;
import mindustry.ai.UnitCommand;
import mindustry.async.PhysicsProcess;
import mindustry.entities.EntityCollisions;
import mindustry.world.Tile;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.payloads.UnitPayload;

/** Validate the full pair of direct admission tests on each payload block. */
public final class CheckUnitEntry {
    static int approaches(Path path)throws Exception{
        Vars.collisions=new EntityCollisions();
        Vars.unitPhysics=new PhysicsProcess();
        int steps=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            while(in.available()>0){
                var type=Vars.content.unit(in.readShort());
                var block=Vars.content.block(in.readShort());
                int id=in.readInt();
                for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
                var tile=Vars.world.tile(20,20);
                tile.setBlock(block,Team.sharded,0);
                CheckPathfinder.pack();
                Vars.controlPath=new mindustry.ai.ControlPathfinder();
                var u=type.create(Team.sharded);
                u.set(in.readFloat(),160f);
                u.id=id;
                u.rotation=175f;
                u.add();
                var ai=u.command();
                ai.command(UnitCommand.enterPayloadCommand);
                ai.commandPosition(new Vec2(157f,161f));
                CheckTerrain.equal(type+" snap",160f,ai.targetPos.x);
                for(int tick=1;tick<=900;tick++){
                    Time.delta=1f;
                    Time.update();
                    Time.time=1000f+tick;
                    u.update();
                    CheckPathfinder.work();
                    steps++;
                    String key=type+" "+block+" tick="+tick;
                    if(in.readBoolean()!=!u.isAdded())throw new AssertionError(key+" admission differs");
                    if(!u.isAdded()){
                        if(tile.build.getPayload()==null || ai.command!=UnitCommand.moveCommand || ai.targetPos!=null)
                            throw new AssertionError(key+" missing payload or stale target");
                        break;
                    }
                    CheckTerrain.equal(key+" x",in.readFloat(),u.x);
                    CheckTerrain.equal(key+" y",in.readFloat(),u.y);
                    CheckTerrain.equal(key+" vx",in.readFloat(),u.vel.x);
                    CheckTerrain.equal(key+" vy",in.readFloat(),u.vel.y);
                    CheckTerrain.equal(key+" rotation",in.readFloat(),u.rotation);
                    CheckTerrain.equal(key+" elevation",in.readFloat(),u.elevation);
                }
                tile.setAir();
            }
        }
        return steps;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Vars.state.rules.unitCap=1000;
        Groups.resize(-250,-250,820,820);
        int tests=0,entered=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"entry.bin"))))){
            while(in.available()>0){
                var block=Vars.content.block(in.readShort());
                var tile=Vars.world.tile(20,20);
                tile.setBlock(block,Team.sharded,0);
                var b=tile.build;
                for(var type:Vars.content.units()){
                    var u=type.create(Team.sharded);
                    boolean coreShip=type.id>=35 && type.id<=37 || type.id>=58 && type.id<=60;
                    for(int source=0;source<(coreShip?2:1);source++){
                        u.spawnedByCore=source==1;
                        for(int i=0;i<12;i++){
                            u.set(in.readFloat(),in.readFloat());
                            boolean oxide=in.readBoolean();
                            boolean jar=type.allowedInPayloads && b.canControlSelect(u) && b.acceptPayload(b,new UnitPayload(u));
                            if(oxide!=jar)throw new AssertionError(block+" "+type+" #"+i+" core="+u.spawnedByCore+" at "+u.x+","+u.y+" Oxide="+oxide+" JAR="+jar);
                            if(jar)entered++;
                            tests++;
                        }
                    }
                }
                tile.setAir();
            }
        }
        CheckLogicEntry.check(Path.of(args[0]));
        int steps=approaches(Path.of(args[0],"entry-routes.bin"));
        CheckLogicFreight.check(Path.of(args[0]));
        CheckCarrierRemoval.check(Path.of(args[0]));
        CheckPassengerOrders.check(Path.of(args[0]));
        System.out.println("OK unit entry build="+Version.buildString()+" tests="+tests+" entered="+entered+" steps="+steps);
    }
}
