import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.ai.types.*;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.entities.Puddles;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.LAccess;
import mindustry.world.Tile;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Replay unmodified wave controllers on a complete core field. Hold reload
 * high so the targets stay available for the movement and lock comparisons. */
public final class CheckWaveAI {
    static int routes,ticks,shots,triggers,errors,crawling,drained;
    static java.lang.reflect.Field target,fallback,delegate;
    static int key(Teamc body){
        return body==null?-1:body instanceof Building b?b.pos():body.id();
    }
    static void trace(DataInputStream in)throws Exception{
        int kind=in.readShort(),id=in.readInt(),floor=in.readShort(),mode=in.readInt(),other=in.readInt();
        int worker=mode>=16?mode-14:0;
        if(worker!=0)mode=0;
        boolean live=mode==5;
        if(live)mode=1;
        Vars.world.setGenerating(true);
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=true;
        Vars.state.rules.randomWaveAI=mode==3 || mode>=6 && mode<14;
        Vars.state.rules.coreCapture=mode==15;
        Vars.state.wave=mode>=6?mode-5:17;
        Vars.indexer=new BlockIndexer();
        Vars.pathfinder=new Pathfinder();
        Vars.spawner=new WaveSpawner();
        Vars.avoidance=new mindustry.async.AvoidanceProcess();
        Vars.avoidance.init();
        Time.time=0f;
        for(int j=0;j<72;j++)for(int i=0;i<72;i++)
            Vars.world.tiles.set(i,j,new Tile(i,j,floor,0,0));
        var buildings=new java.util.ArrayList<Tile>();
        for(int left=in.readInt();left>0;left--){
            var tile=Vars.world.tile(in.readInt());
            int block=in.readShort();
            tile.setBlock(Vars.content.block(block),Team.get(in.readUnsignedByte()),0);
            if(tile.build instanceof CoreBuild core)Vars.state.teams.registerCore(core);
            if(block==308||block==315||block==182)tile.build.items.set(mindustry.content.Items.copper,1);
            tile.build.efficiency=1f;
            if(mode>=6 && (block==325||block==345||block==384||block==426))tile.build.enabled=false;
            Vars.indexer.addIndex(tile);
            buildings.add(tile);
        }
        byte[] controller=worker!=0?in.readNBytes(in.readUnsignedShort()):null;
        int[] mounts=new int[in.readInt()];
        for(int i=0;i<mounts.length;i++)mounts[i]=in.readUnsignedByte();
        int duration=in.readInt();
        CheckPathfinder.pack();
        arc.math.Mathf.rand.setSeed(9000+kind);
        var u=Vars.content.unit(kind).create(Team.crux);
        u.set(96f,207f);
        u.id=id;
        u.rotation=137f;
        if(worker!=0){
            if(u.isCommandable())throw new AssertionError("expected a wave controller");
            try(var packet=new DataInputStream(new ByteArrayInputStream(controller))){
                u.controller(mindustry.io.TypeIO.readController(arc.util.io.Reads.get(packet),u.controller()));
                if(packet.read()!=-1)throw new AssertionError("trailing command");
            }
        }
        u.add();
        u.updateLastPosition();
        for(var m:u.mounts)m.reload=1_000_000f;
        Tile[] pools=kind==56||kind==57?new Tile[]{Vars.world.tile(11,30),Vars.world.tile(16,35),Vars.world.tile(21,37)}:null;
        if(pools!=null){
            u.health=10f;
            for(Tile tile:pools)Puddles.deposit(tile,mindustry.content.Liquids.neoplasm,19.25f);
        }
        Unit mobile=null,adjacent=null;
        if(other!=-1){
            mobile=Vars.content.unit(mode==4?3:mode==2?15:0).create(mode==4?Team.crux:Team.sharded);
            mobile.id=other;
            mobile.set(240f,244f);
            mobile.add();
            mobile.health=1_000_000f;
            if(mode==4){
                adjacent=Vars.content.unit(0).create(Team.crux);
                adjacent.id=other+1;
                adjacent.set(115f,175f);
                adjacent.add();
            }
        }
        var field=Vars.pathfinder.getField(u.team,u.type.flowfieldPathType,Pathfinder.fieldCore);
        var preload=Pathfinder.class.getDeclaredMethod("preloadPath",Pathfinder.Flowfield.class);
        preload.setAccessible(true);
        preload.invoke(Vars.pathfinder,field);
        if(!field.hasTargets() || !field.hasCompleteWeights())throw new AssertionError("incomplete field");
        if(live)Vars.world.setGenerating(false);
        routes++;
        boolean reported=false;
        for(int t=1;t<=duration;t++){
            Time.delta=1f;
            Time.update();
            Time.time=1000f+t;
            if(mobile!=null){
                mobile.set(in.readFloat(),in.readFloat());
                if(t==1)mobile.updateLastPosition();
                if(mode!=4 && t==285)mobile.remove();
            }
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            if(t==1)arc.math.Mathf.rand.setSeed(4810);
            u.update();
            // Refresh the frontier synchronously. Live TileChange events
            // only repack affected tiles. Map loads repack all positions.
            if(buildings.removeIf(tile->tile.build==null)){
                if(!live){
                    Vars.pathfinder=new Pathfinder();
                    CheckPathfinder.pack();
                    field=Vars.pathfinder.getField(u.team,u.type.flowfieldPathType,Pathfinder.fieldCore);
                }
                preload.invoke(Vars.pathfinder,field);
            }
            var ai=(AIController)u.controller();
            if(worker!=0){
                if(!(ai instanceof CommandAI command) || command.currentCommand().id!=worker)
                    throw new AssertionError("lost worker command "+u.type);
                ai=(AIController)delegate.get(command);
                if(!(ai instanceof BuilderAI))throw new AssertionError("missing BuilderAI "+u.type);
                Object active=fallback.get(ai);
                if(u.type.flying?!(active instanceof FlyingAI):!(active instanceof GroundAI))
                    throw new AssertionError("unexpected fallback "+active+" for "+u.type);
            }
            if(fallback.get(ai) instanceof AIController override)ai=override;
            ticks++;
            String diff=null;
            boolean shooting=in.readBoolean();
            float aimX=in.readFloat(),aimY=in.readFloat();
            if(shooting!=u.isShooting || aimX!=u.aimX || aimY!=u.aimY)
                diff="focus Rust=("+aimX+","+aimY+","+shooting+") JAR=("+u.aimX+","+u.aimY+","+u.isShooting+")";
            if(u.sense(LAccess.shooting)!=(u.isShooting?1.:0.) || u.sense(LAccess.shootX)!=u.aimX/8f ||
                u.sense(LAccess.shootY)!=u.aimY/8f)throw new AssertionError("weapon sensors "+u.type);
            float[] values={u.x,u.y,u.vel.x,u.vel.y,u.rotation,u.elevation};
            for(int j=0;j<values.length;j++){
                float actual=in.readFloat();
                if(actual!=values[j] && diff==null)
                    diff="value "+j+" Oxide="+actual+" JAR="+values[j]+" "+java.util.Arrays.toString(values);
            }
            String sync=CheckUnitFocus.compare(in,u,t);
            if(diff==null)diff=sync;
            int main=in.readInt(),leader=in.readInt();
            boolean explode=in.readBoolean();
            boolean suicide=ai instanceof SuicideAI && u.mounts[0].shoot;
            if(suicide)triggers++;
            int following=ai instanceof FlyingFollowAI follow?key(follow.following):-1;
            int chosen=key((Teamc)target.get(ai));
            if(diff==null && (main!=chosen || leader!=following || suicide!=explode))
                diff="target Oxide=("+main+","+leader+","+explode+") JAR=("+chosen+","+following+","+suicide+")";
            for(int index:mounts){
                int lock=in.readInt();
                boolean rotate=in.readBoolean(),shoot=in.readBoolean();
                float x=in.readFloat(),y=in.readFloat();
                var m=u.mounts[index];
                if(m.shoot)shots++;
                int found=key(m.target);
                if(diff==null && (found!=lock || shoot!=m.shoot || rotate!=m.rotate || (lock!=-1 || rotate) && (m.aimX!=x||m.aimY!=y)))
                    diff="mount "+index+" Oxide=("+lock+","+rotate+","+shoot+","+x+","+y+") JAR=("+found+","+m.rotate+","+m.shoot+","+m.aimX+","+m.aimY+")";
            }
            if(pools!=null){
                crawling++;
                float health=in.readFloat();
                if(diff==null && health!=u.health)diff="health Oxide="+health+" JAR="+u.health;
                for(Tile tile:pools){
                    float left=in.readFloat(),amount=Puddles.get(tile).amount;
                    if(diff==null && left!=amount)diff="pool "+tile+" Oxide="+left+" JAR="+amount;
                    if(amount<19.25f)drained++;
                }
                float next=in.readFloat(),sample=arc.math.Mathf.rand.nextFloat();
                if(diff==null && next!=sample)diff="next draw Oxide="+next+" JAR="+sample;
            }
            if(diff!=null && !reported){
                System.err.println(u.type+" #"+mode+" t="+t+" "+diff);
                errors++;
                reported=true;
            }
        }
        if(pools!=null)for(Tile tile:pools)Puddles.get(tile).remove();
        u.remove();
        if(mobile!=null && mobile.isAdded())mobile.remove();
        if(adjacent!=null)adjacent.remove();
    }

    static void init()throws Exception{
        Version.init();
        CheckPathfinder.init(72,72);
        Vars.collisions=new EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-250,-250,1100,1100);
        target=AIController.class.getDeclaredField("target");
        fallback=AIController.class.getDeclaredField("fallback");
        target.setAccessible(true);
        fallback.setAccessible(true);
        delegate=CommandAI.class.getDeclaredField("commandController");
        delegate.setAccessible(true);
    }

    static void workers(String folder)throws Exception{
        int old=routes,steps=ticks,prior=shots,bodies=CheckUnitFocus.samples;
        var file=Path.of(folder,"wave-workers-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
            while(in.available()>0)trace(in);
        }
        if(errors>0 || routes-old!=22 || ticks-steps!=10560 || shots-prior!=9064 || CheckUnitFocus.samples-bodies!=396)
            throw new AssertionError(errors+" saved worker routes differ out of "+(routes-old));
        System.out.println("Worker routes="+(routes-old)+" ticks="+(ticks-steps)+" shots="+(shots-prior)+
            " sync="+(CheckUnitFocus.samples-bodies));
    }

    static void diversions(String folder)throws Exception{
        int old=routes,steps=ticks,prior=shots,bodies=CheckUnitFocus.samples;
        var file=Path.of(folder,"wave-diversions-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
            while(in.available()>0)trace(in);
        }
        if(errors>0 || routes-old!=110 || ticks-steps!=17490 || shots-prior!=13600 || CheckUnitFocus.samples-bodies!=770)throw new AssertionError(errors+" strategic routes differ out of "+(routes-old));
        System.out.println("Strategic routes="+(routes-old)+" ticks="+(ticks-steps)+" shots="+(shots-prior)+
            " sync="+(CheckUnitFocus.samples-bodies));
    }

    public static void main(String[] args)throws Exception{
        init();
        var file=Path.of(args[0],"wave-ai-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
            while(in.available()>0)trace(in);
        }
        if(errors>0)throw new AssertionError(errors+" routes differ out of "+routes);
        System.out.println("OK wave AI build="+Version.buildString()+" routes="+routes+" ticks="+ticks+" shots="+shots+" triggers="+triggers+" crawler-steps="+crawling+" consumed-pool-samples="+drained+" weapon-sensors="+(3*ticks)+" sync="+CheckUnitFocus.samples);
        diversions(args[0]);
        workers(args[0]);
    }
}
