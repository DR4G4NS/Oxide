import arc.Core;
import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.GameState;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.ControlBlock;

/** Drive Player.update and CoreBuild.requestSpawn on a headless world.
 * Only the pilot updates, so the initial impulse and weapon reload can be
 * compared before the new ship takes a turn in the unit group. */
public final class CheckRespawn {
    static int cases,steps,buildings,spawns,dead,second,syncs,rejoins;
    static String context;
    static void check(String field,double rust,double jar){
        if(rust!=jar)throw new AssertionError(context+" "+field+" Rust="+rust+" JAR="+jar);
    }
    static void core(Team team,int x,int y,int block){
        Tile t=Vars.world.tile(x,y);
        t.setBlock(Vars.content.block(block),team);
        t.build.onProximityUpdate();
        Vars.indexer.addIndex(t);
    }
    static void run(DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        var rules=Vars.state.rules;
        rules.pvp=true;
        rules.waves=false;
        var team=Team.get(in.readUnsignedByte());
        int block=in.readShort(),mode=in.readUnsignedByte();
        int fixture=in.readShort(),extra=in.readShort();
        rules.env=in.readInt();
        Time.delta=in.readFloat();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        core(Team.crux,33,6,341);
        if(mode!=1)core(team,8,8,block);
        if(extra!=0)core(team,29,28,extra);
        var actor=Player.create();
        actor.id=1;
        actor.name="pilot";
        actor.color.set(arc.graphics.Color.white);
        actor.team(team);
        var tile=Vars.world.tile(20,21);
        Unit body;
        if(fixture<0){
            body=Vars.content.unit(0).create(team);
            body.set(tile);
            body.add();
        }else{
            tile.setBlock(Vars.content.block(fixture),team);
            body=((ControlBlock)tile.build).unit();
        }
        actor.unit(body);
        actor.update();
        if(actor.dead())throw new AssertionError("control failed");
        if(mode>=8){
            actor.add();
            actor.shooting=true;
            Vars.world.tile(8,8).remove();
            actor.update();
            if(actor.unit()!=body || actor.dead() || actor.bestCore()!=null || body.spawnedByCore)
                throw new AssertionError("pilot lost the surviving tower");
            var expected=in.readNBytes(in.readUnsignedShort());
            var saved=new ByteArrayOutputStream();
            actor.writeSync(Writes.get(new DataOutputStream(saved)));
            if(!Arrays.equals(expected,saved.toByteArray()))throw new AssertionError("tower sync "
                + Arrays.toString(expected)+" vs "+Arrays.toString(saved.toByteArray()));
            actor.con=new mindustry.net.NetConnection("127.0.0.1"){
                public void send(Object data,boolean reliable){}
                public void close(){}
            };
            actor.con.hasConnected=true;
            mindustry.core.NetServer.onDisconnect(actor,"fixture");
            if(actor.unit()!=null || body.isPlayer() || actor.isAdded())
                throw new AssertionError("stale controller after disconnect");
            actor=Player.create();
            actor.id=2;
            actor.name="pilot";
            actor.color.set(arc.graphics.Color.white);
            actor.team(team);
            actor.checkSpawn();
            if(!actor.dead() || actor.unit()!=null)throw new AssertionError("ghost avatar");
            rejoins++;
        }else if(fixture<0)body.kill();
        else{
            if(mode==0||mode==7)tile.remove();
            else{
                tile.build.damage(10f);
                if(actor.dead())throw new AssertionError("premature release");
                tile.build.damage(10000f);
                if(!actor.dead())throw new AssertionError("retained control after damage");
            }
            tile.setBlock(Vars.content.block(fixture),team);
            buildings++;
        }
        boolean replaced=false;
        for(int tick=1;tick<=420;tick++){
            context="team="+team+" block="+block+" mode="+mode+" tick="+tick;
            if(((mode==1 || mode>=8) && tick==76)||(mode==5 && tick==111))core(team,8,8,block);
            if(mode==2 && tick==146)rules.env=1;
            if(mode==4 && tick==10)Vars.world.tile(29,28).remove();
            if(mode==5 && tick==17)Vars.world.tile(8,8).remove();
            var best=actor.bestCore();
            check("best",in.readInt(),best==null?-1:best.pos());
            actor.update();
            boolean spawned=!actor.dead() && !replaced;
            check("spawn",in.readUnsignedByte(),spawned?1:0);
            check("dead",in.readUnsignedByte(),actor.dead()?1:0);
            check("clock",in.readFloat(),actor.deathTimer);
            if(actor.dead())dead++;
            if(spawned){
                replaced=true;
                spawns++;
                if(best==Vars.world.build(29,28))second++;
                var ship=actor.unit();
                // IDs in this isolated process also count temporary tile entities.
                // Match the ID assigned to the new body by the Rust server.
                ship.id=in.readInt();
                if(!ship.spawnedByCore || ship.team!=team || ship.getPlayer()!=actor)
                    throw new AssertionError(context+" missing pilot");
                check("kind",in.readShort(),ship.type.id);
                check("x",in.readFloat(),ship.x);
                check("y",in.readFloat(),ship.y);
                check("health",in.readFloat(),ship.health);
                check("rotation",in.readFloat(),ship.rotation);
                check("vx",in.readFloat(),ship.vel.x);
                check("vy",in.readFloat(),ship.vel.y);
                check("guns",in.readUnsignedByte(),ship.mounts.length);
                for(var gun:ship.mounts)check("reload",in.readFloat(),gun.reload);
            }
            if(tick%6==0||spawned||tick==1){
                var rust=in.readNBytes(in.readUnsignedShort());
                var buffer=new ByteArrayOutputStream();
                actor.writeSync(Writes.get(new DataOutputStream(buffer)));
                var jar=buffer.toByteArray();
                int mismatch=Arrays.mismatch(rust,jar);
                if(mismatch!=-1)throw new AssertionError(context+" player sync at byte "+mismatch+
                    " Rust="+Arrays.toString(rust)+" JAR="+Arrays.toString(jar));
                syncs++;
            }
            steps++;
        }
        if(!replaced)throw new AssertionError(context+" player never respawned");
        cases++;
    }
    static int docks;
    static Unit take(Player actor,int kind,int x,int y){
        var unit=Vars.content.unit(kind).create(actor.team());
        unit.set(x,y);
        unit.add();
        mindustry.input.InputHandler.unitControl(actor,unit);
        if(actor.unit()!=unit)throw new AssertionError(context+" possession rejected");
        return unit;
    }
    static void dock(DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.state.rules.env=1;
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        int kind=in.readShort(),mode=in.readUnsignedByte(),target=in.readShort();
        float angle=in.readFloat(),elevation=in.readFloat();
        context="ship "+kind+" mode "+mode+" rotation "+angle;
        var team=Team.sharded;
        core(team,8,8,kind+284);
        var actor=Player.create();
        actor.team(team);
        var old=Vars.content.unit(kind).create(team);
        old.spawnedByCore=true;
        old.add();
        actor.unit(old);
        if(mode==4||mode==6)take(actor,0,80,80);
        Unit left;
        if(target<0){
            var tile=Vars.world.tile(20,21);
            tile.setBlock(Vars.content.block(349),team);
            left=((ControlBlock)tile.build).unit();
            mindustry.input.InputHandler.unitControl(actor,left);
        }else{
            left=take(actor,target,160,168);
        }
        left.rotation=angle;
        left.elevation=elevation;
        if(old.isAdded()||actor.unit()!=left||left.dockedType!=old.type)
            throw new AssertionError(context+" invalid control transfer");
        if(mode==5||mode>=7)Vars.world.tile(8,8).remove();
        if(mode>=8)core(team,29,28,342+(kind-57)%3);
        if(mode==8)left.dockedType=null;
        mindustry.input.InputHandler.unitClear(actor);
        var ship=actor.unit();
        if(actor.dead()||left.isPlayer()||ship.id==old.id||!ship.spawnedByCore||
           ship.getPlayer()!=actor||Groups.unit.count(u->u.spawnedByCore)!=1)
            throw new AssertionError(context+" invalid dock");
        check("type",in.readShort(),ship.type.id);
        check("x",in.readFloat(),ship.x);
        check("y",in.readFloat(),ship.y);
        check("rotation",in.readFloat(),ship.rotation);
        check("health",in.readFloat(),ship.health);
        check("vx",in.readFloat(),ship.vel.x);
        check("vy",in.readFloat(),ship.vel.y);
        check("guns",in.readUnsignedByte(),ship.mounts.length);
        for(var gun:ship.mounts)check("reload",in.readFloat(),gun.reload);
        docks++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        arc.util.Log.level=arc.util.Log.LogLevel.warn;
        CheckPathfinder.init(40,40);
        Core.graphics=new arc.mock.MockGraphics();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Vars.collisions=new mindustry.entities.EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Groups.resize(-200,-200,720,720);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"respawn.bin"))))){
            while(in.available()>0)run(in);
        }
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"docking.bin"))))){
            while(in.available()>0)dock(in);
        }
        if(spawns==0||second==0||dead==0||buildings==0)throw new AssertionError("missing transitions");
        System.out.println("OK respawn build="+Version.buildString()+" cases="+cases+" ticks="+steps+
            " buildings="+buildings+" spawns="+spawns+" waiting="+dead+" second="+second+" syncs="+syncs+" rejoins="+rejoins+" docks="+docks);
    }
}
