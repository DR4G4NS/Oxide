import arc.Core;
import arc.Events;
import arc.math.Mathf;
import arc.math.geom.Vec2;
import arc.util.*;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.ai.types.CommandAI;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Drive the initialized server's RtsAI. Compare clocks on every frame and
 * inspect the live orders before the individual controllers act on them. */
public final class CheckSquads {
    static int cases, visits, orders, errors, ticks, estimates;
    static String key, problem;
    static void check(String field,double rust,double v){
        if(rust!=v && problem==null)problem=field+" rust="+rust+" JAR="+v;
    }

    static void trace(DataInputStream in)throws Exception{
        int mode=in.readInt();
        Team team=Team.get(in.readUnsignedByte());
        int seed=in.readInt(),floor=in.readShort(),steps=in.readInt();
        key=team+" mode="+mode+" seed="+seed;
        problem=null;
        Groups.clear();
        Time.clear();
        Time.delta=1;
        Time.time=41.25f;
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.controlPath=new ControlPathfinder();
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=true;
        var r=team.rules();
        r.rtsAi=true;
        r.rtsMinSquad=in.readInt();
        r.rtsMaxSquad=in.readInt();
        r.rtsMinWeight=in.readFloat();
        r.aiCoreSpawn=in.readBoolean();
        for(int y=0;y<128;y++)for(int x=0;x<160;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,floor,0,0));
        int sites=in.readInt();
        for(int i=0;i<sites;i++){
            var t=Vars.world.tile(in.readInt());
            t.setBlock(Vars.content.block(in.readShort()),Team.get(in.readUnsignedByte()),0);
            if(t.build instanceof CoreBuild b)Vars.state.teams.registerCore(b);
            Vars.indexer.addIndex(t);
            if(in.readBoolean()){
                for(int j=0;j<8;j++)t.build.handleItem(t.build,Vars.content.item(0));
                t.build.potentialEfficiency=1;
            }
        }
        int units=in.readInt();
        for(int i=0;i<units;i++){
            int id=in.readInt();
            var owner=Team.get(in.readUnsignedByte());
            var u=Vars.content.unit(in.readShort()).create(owner);
            u.set(in.readFloat(),in.readFloat());
            u.flag=in.readDouble();
            u.rotation=0;
            u.id=id;
            u.add();
            u.updateLastPosition();
            if(in.readBoolean())u.command().commandPosition(new Vec2(780,516));
            if(mode==21 && i==0)u.command().unreachableBuildings.add((86<<16)|30);
        }
        Vars.state.teams.updateTeamStats();
        CheckPathfinder.pack();
        Mathf.rand.setSeed(seed);
        var ai=team.data().rtsAi=new RtsAI(team.data());
        ai.update();
        int hits=in.readInt();
        for(int i=0;i<hits;i++){
            var b=Vars.world.tile(in.readInt()).build;
            Events.fire(new EventType.BuildDamageEvent().set(b,null));
        }
        if(!team.data().units.isEmpty()){
            var estimate=RtsAI.class.getDeclaredMethod("estimateStats",float.class,float.class,float.class,float.class,float.class,float.class,boolean.class);
            estimate.setAccessible(true);
            var squad=team.data().units;
            float x=squad.sumf(u->u.x)/squad.size, y=squad.sumf(u->u.y)/squad.size;
            float hp=squad.sumf(u->u.health), dps=squad.sumf(u->u.type.dpsEstimate);
            for(var p:new float[][]{{688,240},{872,553},{729,890}}){
                float w=(Float)estimate.invoke(ai,x,y,p[0],p[1],dps,hp,squad.first().isFlying());
                check("weight "+p[1],in.readFloat(),w);
                estimates++;
            }
        }
        var timers=RtsAI.class.getDeclaredField("timer");
        timers.setAccessible(true);
        float[] clock=((Interval)timers.get(ai)).getTimes();
        for(int t=1;t<=steps;t++){
            Time.time=41.25f+t;
            ai.update();
            if(clock[0]==Time.time)visits++;
            check("clock at "+t,in.readFloat(),clock[0]);
            check("spawn at "+t,in.readFloat(),clock[1]);
            check("population at "+t,in.readInt(),Groups.unit.size());
            if(Groups.unit.size()!=units){
                units=Groups.unit.size();
                Vars.state.teams.updateTeamStats();
            }
            ticks++;
        }
        int n=in.readInt();
        check("population",n,Groups.unit.size());
        for(int i=0;i<n;i++){
            var u=i<Groups.unit.size()?Groups.unit.index(i):null;
            var cmd=u!=null && u.controller() instanceof CommandAI a ? a : null;
            var target=cmd==null?null:cmd.attackTarget;
            var p=cmd==null?null:cmd.targetPos;
            int type=target==null?0:target instanceof Building?1:2;
            int id=target==null?-1:target instanceof Building b?b.pos():target.id();
            if(type!=0 || p!=null)orders++;
            check("unit "+i,in.readShort(),u==null?-1:u.type.id);
            check("team "+i,in.readUnsignedByte(),u==null?-1:u.team.id);
            check("x "+i,in.readFloat(),u==null?-1:u.x);
            check("y "+i,in.readFloat(),u==null?-1:u.y);
            check("flag "+i,in.readDouble(),u==null?-1:u.flag);
            check("order "+i,in.readUnsignedByte(),type);
            check("target "+i,in.readInt(),id);
            check("destination x "+i,in.readFloat(),p==null?-1:p.x);
            check("destination y "+i,in.readFloat(),p==null?-1:p.y);
        }
        check("random stream",in.readFloat(),Mathf.rand.nextFloat());
        if(problem!=null && errors++<40)System.err.println(key+" "+problem);
        cases++;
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
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"squads.bin"))))){
            while(in.available()>0)trace(in);
        }
        if(errors>0)throw new AssertionError(errors+" squad differences");
        System.out.println("OK squads build="+Version.buildString()+" cases="+cases+" ticks="+ticks+" decisions="+visits+" orders="+orders+" weights="+estimates);
    }
}
