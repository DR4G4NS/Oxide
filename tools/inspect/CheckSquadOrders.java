import arc.Core;
import arc.Events;
import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Decisions are made by RtsAI. Run each assigned unit for eleven seconds,
 * including the regular reassessment interval and blocked destinations. */
public final class CheckSquadOrders {
    static int routes, ticks, moving, differences, rejected;
    static void run(DataInputStream in)throws Exception{
        int mode=in.readInt(), kind=in.readShort();
        var team=Team.crux;
        Groups.clear();
        Time.clear();
        Time.time=1000;
        Time.delta=1;
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.controlPath=new ControlPathfinder();
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=true;
        var rule=team.rules();
        rule.rtsAi=true;
        rule.rtsMinSquad=rule.rtsMaxSquad=1;
        rule.aiCoreSpawn=false;
        for(int y=0;y<128;y++)for(int x=0;x<160;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        int sites=in.readInt();
        for(int i=0;i<sites;i++){
            var t=Vars.world.tile(in.readInt());
            t.setBlock(Vars.content.block(in.readShort()),Team.get(in.readUnsignedByte()),0);
            if(t.build instanceof CoreBuild b)Vars.state.teams.registerCore(b);
            Vars.indexer.addIndex(t);
        }
        Unit u=Vars.content.unit(kind).create(team);
        u.id=in.readInt();
        u.set(248,425);
        u.rotation=137;
        u.add();
        u.updateLastPosition();
        var cmd=u.command();
        cmd.command(UnitCommand.moveCommand);
        cmd.setStance(UnitStance.holdFire);
        if(mode==1||mode==2){
            int id=in.readInt();
            Unit v=Vars.content.unit(in.readShort()).create(Team.sharded);
            v.set(in.readFloat(),in.readFloat());
            v.id=id;
            v.add();
            v.updateLastPosition();
        }
        Vars.state.teams.updateTeamStats();
        CheckPathfinder.pack();
        Mathf.rand.setSeed(7000);
        var ai=team.data().rtsAi=new RtsAI(team.data());
        ai.update();
        if(mode>=1 && mode<=3)Events.fire(new EventType.BuildDamageEvent().set(Vars.world.tile(72,56).build,null));
        var field=ControlPathfinder.class.getDeclaredField("unitRequests");
        field.setAccessible(true);
        var requests=(arc.struct.ObjectMap<?,?>)field.get(Vars.controlPath);
        Object prior=null;
        java.lang.reflect.Field stamp=null;
        int since=0;
        boolean error=false;
        for(int t=1;t<=660;t++){
            Events.fire(EventType.Trigger.update);
            Vars.state.updateId++;
            Time.delta=1;
            Time.update();
            Time.time=1120+t;
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            ai.update();
            @SuppressWarnings("unchecked")
            Object req=((arc.struct.ObjectMap<Unit,Object>)requests).get(u);
            if(req!=null){
                if(req!=prior){
                    prior=req;
                    since=t-1;
                    stamp=req.getClass().getDeclaredField("lastRecomputeTime");
                    stamp.setAccessible(true);
                }
                stamp.setLong(req,Time.millis()-(t-since>=60?1001:0));
            }
            u.update();
            CheckPathfinder.work();
            int type=in.readUnsignedByte(), id=in.readInt(), bad=in.readInt();
            var a=cmd.attackTarget;
            int tag=a==null ? 0 : a instanceof Building?1:2;
            int target=a==null?-1:a instanceof Building b?b.pos():a.id();
            String problem=null;
            if(tag!=type || target!=id || bad!=cmd.unreachableBuildings.size)
                problem="order rust="+type+"/"+id+"/"+bad+" JAR="+tag+"/"+target+"/"+cmd.unreachableBuildings.size;
            var p=cmd.targetPos;
            float[] expected={u.x,u.y,u.vel.x,u.vel.y,u.rotation,u.elevation,p==null?-1:p.x,p==null?-1:p.y};
            for(int j=0;j<expected.length;j++){
                float f=in.readFloat();
                if(f!=expected[j] && problem==null)problem="value "+j+" Rust="+f+" JAR="+expected[j]+" state="+java.util.Arrays.toString(expected);
            }
            if(!error && problem!=null){
                System.err.println(u.type+" #"+mode+" t="+t+" "+problem);
                differences++;
                error=true;
            }
            if(Math.abs(u.vel.x)+Math.abs(u.vel.y)>0.0001f)moving++;
            ticks++;
        }
        rejected+=cmd.unreachableBuildings.size;
        routes++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(160,128);
        Vars.collisions=new EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Vars.fogControl=new FogControl();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-250,-250,1900,1600);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"squad-flight.bin"))))){
            while(in.available()>0)run(in);
        }
        if(differences!=0)throw new AssertionError("squad differences "+differences);
        System.out.println("OK squad orders build="+Version.buildString()+" routes="+routes+" ticks="+ticks+" moving="+moving+" rejected="+rejected);
    }
}
