import arc.Core;
import arc.math.geom.Vec2;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Keep fire control off to measure track and segment contact in Unit.update. */
public final class CheckTracks {
    static int ticks, deaths, failures, comparisons;
    static String problem;
    static void check(String name, float rust, float reference){
        comparisons++;
        if(!(Math.abs(rust-reference)<=0.000001f) && problem==null)
            problem=name+" rust="+rust+" reference="+reference;
    }

    static void run(DataInputStream in) throws Exception {
        int kind=in.readShort(),mode=in.readUnsignedByte();
        boolean base=in.readBoolean();
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.state.rules.unitDamageMultiplier=0.6f;
        Vars.state.rules.unitCap=1000;
        for(int x=0;x<40;x++)for(int y=0;y<40;y++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,x==20&&y==20?107:0));
        int n=in.readInt();
        Tile[] sites=new Tile[n];
        for(int i=0;i<n;i++){
            Tile t=Vars.world.tile(in.readInt());
            t.setBlock(Vars.content.block(in.readShort()),Team.get(in.readUnsignedByte()),0);
            Vars.indexer.addIndex(t);
            sites[i]=t;
        }

        var u=Vars.content.unit(kind).create(Team.sharded);
        u.controller(new AIController(){@Override public void updateUnit(){}});
        u.set(160f,160f);
        u.rotation=0;
        u.add();
        u.updateLastPosition();
        if(mode==3 || mode==4)u.apply(Vars.content.statusEffects().get(mode==3 ? 20 : 14),1000f);
        String key=u.type+" mode="+mode+(base?" base":" live");
        boolean failed=false;
        for(int tick=0;tick<120;tick++){
            Time.delta=new float[]{1,0.75f,1.25f,0.5f}[tick%4];
            Time.update();
            Time.time=1000f+tick;
            if(mode==1 || mode==3 || mode==4)u.moveAt(new Vec2(1f,0f));
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            u.vel.set(mode>=2 && (mode!=5 || tick%30<20) ? tick%2==0 ? 0.25f : -0.25f : 0,0);
            arc.math.Mathf.rand.setSeed(5880+tick);
            u.update();
            problem=null;
            if(mode!=3 && mode!=4)check("RNG",in.readFloat(),arc.math.Mathf.rand.nextFloat());
            check("x",in.readFloat(),u.x);
            check("y",in.readFloat(),u.y);
            check("speed",in.readFloat(),u.speed());
            check("prop",in.readShort(),Vars.world.tile(20,20).block().id);
            for(int i=0;i<n;i++){
                var b=sites[i].build;
                check("building "+i,in.readFloat(),b==null?0:b.health);
                if(tick==119 && b==null)deaths++;
            }
            if(problem!=null && !failed){
                System.err.println(key+" tick="+tick+" "+problem);
                failed=true;
                failures++;
            }
            ticks++;
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Vars.collisions=new EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-250,-250,900,900);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"tracks.bin"))))){
            for(int i=0;i<84;i++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing track data");
        }
        if(failures!=0)throw new AssertionError("track mismatch in "+failures+" cases");
        System.out.println("OK tracks build="+Version.buildString()+" ticks="+ticks+" comparisons="+comparisons+" destroyed="+deaths);
    }
}
