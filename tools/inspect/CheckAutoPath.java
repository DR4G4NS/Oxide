import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.ai.types.LogicAI;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.Team;
import mindustry.gen.Groups;
import mindustry.logic.LUnitControl;
import mindustry.world.Tile;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Complete autoPathfind decisions with one or two cores and spawn exclusions. */
public final class CheckAutoPath {
    static int routes, ticks, errors;

    static void trace(DataInputStream in)throws Exception{
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Vars.indexer=new BlockIndexer();
        Vars.pathfinder=new Pathfinder();
        Vars.spawner=new WaveSpawner();
        int kind=in.readShort(),id=in.readInt(),floor=in.readShort(),mode=in.readInt();
        float x=in.readFloat(),y=in.readFloat();
        for(int j=0;j<40;j++)for(int i=0;i<40;i++)
            Vars.world.tiles.set(i,j,new Tile(i,j,floor,0,0));
        Vars.state.rules.waves=mode>=2;
        Vars.state.rules.dropZoneRadius=12f;
        if(mode>=2)Vars.spawner.getSpawns().add(Vars.world.tile(30,11));
        for(int left=in.readInt();left>0;left--){
            var tile=Vars.world.tile(in.readInt());
            tile.setBlock(Vars.content.block(in.readShort()),Team.get(in.readUnsignedByte()),0);
            if(tile.build instanceof CoreBuild core){
                Vars.state.teams.registerCore(core);
                Vars.indexer.addIndex(tile);
            }
        }
        CheckPathfinder.pack();
        var u=Vars.content.unit(kind).create(Team.sharded);
        u.set(x,y);
        u.id=id;
        u.rotation=137f;
        if(mode!=3 && u.closestEnemyCore()==null)throw new AssertionError("missing core");
        var controller=new LogicAI();
        controller.controller=Vars.world.build(1,1);
        controller.control=LUnitControl.autoPathfind;
        u.controller(controller);
        var field=Vars.pathfinder.getField(u.team,u.type.flowfieldPathType,Pathfinder.fieldCore);
        var preload=Pathfinder.class.getDeclaredMethod("preloadPath",Pathfinder.Flowfield.class);
        preload.setAccessible(true);
        preload.invoke(Vars.pathfinder,field);
        if(!field.hasTargets() || !field.hasCompleteWeights())throw new AssertionError("empty field");
        routes++;
        for(int i=1;i<=540;i++){
            Time.delta=1f;
            Time.update();
            Time.time=1000f+i;
            u.update();
            ticks++;
            float rx=in.readFloat(),ry=in.readFloat(),rvx=in.readFloat(),rvy=in.readFloat(),rot=in.readFloat(),el=in.readFloat();
            if(rx!=u.x||ry!=u.y||rvx!=u.vel.x||rvy!=u.vel.y||rot!=u.rotation||el!=u.elevation){
                System.err.println(u.type+" #"+mode+" t="+i+" Oxide=("+rx+","+ry+","+rvx+","+rvy+","+rot+","+el+") JAR=("+u.x+","+u.y+","+u.vel.x+","+u.vel.y+","+u.rotation+","+u.elevation+")");
                errors++;
                in.skipNBytes((540-i)*24L);
                return;
            }
        }
    }
    static void landings(Path path)throws Exception{
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        for(int j=0;j<40;j++)for(int i=0;i<40;i++)
            Vars.world.tiles.set(i,j,new Tile(i,j,33,0,0));
        var tile=Vars.world.tile(16,16);
        mindustry.gen.Unit u=null,other=null;
        boolean wall=false;
        int tests=0,rises=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            while(in.available()>0){
                int kind=in.readShort(),blocker=in.readShort();
                boolean solid=in.readBoolean();
                if(u==null||u.type.id!=kind){
                    if(u!=null)u.remove();
                    u=Vars.content.unit(kind).create(Team.sharded);
                    u.set(128f,128f);
                    u.add();
                }
                if(other==null||other.type.id!=blocker){
                    if(other!=null)other.remove();
                    other=Vars.content.unit(blocker).create(Team.sharded);
                    other.add();
                }
                if(wall!=solid){
                    if(solid)tile.setBlock(Vars.content.block(216),Team.sharded,0);
                    else tile.setAir();
                    wall=solid;
                }
                other.set(in.readFloat(),in.readFloat());
                other.elevation=in.readFloat();
                float initial=in.readFloat();
                u.elevation=initial;
                Time.delta=in.readFloat();
                Groups.unit.updatePhysics();
                u.updateBoosting(false);
                CheckTerrain.equal("landing "+u.type+" near "+other.type+" #"+tests,in.readFloat(),u.elevation);
                if(u.elevation>initial)rises++;
                tests++;
            }
        }
        if(tests!=20160||rises!=9504)throw new AssertionError("landing cases="+tests+" rises="+rises);
        System.out.println("OK landing build="+Version.buildString()+" tests="+tests+" rises="+rises);
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Vars.collisions=new EntityCollisions();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-250,-250,820,820);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"auto-path.bin"))))){
            while(in.available()>0)trace(in);
        }
        landings(Path.of(args[0],"landing.bin"));
        if(errors!=0)throw new AssertionError(errors+" routes differ out of "+routes);
        System.out.println("OK auto path build="+Version.buildString()+" routes="+routes+" ticks="+ticks);
    }
}
