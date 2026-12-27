import arc.Core;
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

/** Full mobile wave controller and firing pass, including delayed rounds.
 * Sample on launch, before bullet travel can alter the core's health. */
public final class CheckWaveLive {
    static int routes,ticks,launches,missiles,errors;
    static String mismatch;
    static void check(String name,float actual,float expected){
        if(!(Math.abs(actual-expected)<=0.0005f) && mismatch==null)
            mismatch=name+" Oxide="+actual+" JAR="+expected;
    }
    static CoreBuild scene(int floor,int tx,int ty,int block)throws Exception{
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=true;
        Vars.indexer=new BlockIndexer();
        Vars.pathfinder=new Pathfinder();
        Vars.spawner=new WaveSpawner();
        Vars.avoidance=new mindustry.async.AvoidanceProcess();
        Vars.avoidance.init();
        Time.clear();
        Time.time=0;
        var seed=mindustry.entities.Lightning.class.getDeclaredField("lastSeed");
        seed.setAccessible(true);
        seed.setInt(null,0);
        for(int j=0;j<128;j++)for(int i=0;i<128;i++)
            Vars.world.tiles.set(i,j,new Tile(i,j,floor,0,0));
        var tile=Vars.world.tile(tx,ty);
        tile.setBlock(Vars.content.block(block),Team.sharded,0);
        var core=(CoreBuild)tile.build;
        Vars.state.teams.registerCore(core);
        Vars.indexer.addIndex(tile);
        CheckPathfinder.pack();
        return core;
    }

    static void prepare(Unit u)throws Exception{
        u.add();
        u.updateLastPosition();
        var field=Vars.pathfinder.getField(u.team,u.type.flowfieldPathType,Pathfinder.fieldCore);
        var preload=Pathfinder.class.getDeclaredMethod("preloadPath",Pathfinder.Flowfield.class);
        preload.setAccessible(true);
        preload.invoke(Vars.pathfinder,field);
        if(!field.hasTargets() || !field.hasCompleteWeights())throw new AssertionError("incomplete field");
        Time.setInternalTime(240);
        Time.time=240;
    }

    static int naval;

    static void emp(DataInputStream in)throws Exception{
        Groups.clear();
        int block=in.readShort(),seed=in.readInt(),id=in.readInt();
        var core=scene(22,40,100,block);
        Vars.state.rules.blockHealthMultiplier=in.readFloat();
        Vars.state.rules.teams.get(Team.sharded).blockHealthMultiplier=in.readFloat();
        var u=mindustry.content.UnitTypes.navanax.create(Team.crux);
        u.id=id;
        u.set(core.x+80,core.y);
        u.rotation=180;
        prepare(u);
        Mathf.rand.setSeed(seed);
        mismatch=null;
        Bullet shot=null;
        int t=0;
        while(shot==null && t++<12){
            Time.delta=1f;
            Time.update();
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            u.update();
            shot=Groups.bullet.find(b->b.type.id==60);
        }
        if(shot==null)throw new AssertionError("no EMP");
        check("trigger",in.readUnsignedByte(),t);
        check("x",in.readFloat(),shot.x);
        check("y",in.readFloat(),shot.y);
        check("vx",in.readFloat(),shot.vel.x);
        check("vy",in.readFloat(),shot.vel.y);
        check("aimX",in.readFloat(),shot.aimX);
        check("aimY",in.readFloat(),shot.aimY);
        u.remove();
        var pilot=mindustry.content.UnitTypes.alpha.create(Team.sharded);
        pilot.set(core.x,core.y+10);
        pilot.health=350;
        pilot.add();
        pilot.updateLastPosition();
        Groups.unit.updatePhysics();
        Vars.state.teams.updateTeamStats();
        int flight=0;
        while(shot.isAdded() && flight++<40){
            shot.updateLastPosition();
            shot.update();
            Time.update();
        }
        Time.update();
        check("flight",in.readUnsignedByte(),flight);
        check("pilot",in.readFloat(),pilot.health);
        check("core",in.readFloat(),core.health);
        if(mismatch!=null){
            errors++;
            System.err.println(core.block+" seed="+seed+" "+mismatch);
        }
        naval++;
    }

    static void trace(DataInputStream in)throws Exception{
        int kind=in.readShort(),id=in.readInt(),floor=in.readShort(),duration=in.readInt();
        var core=scene(floor,64,64,339);
        core.maxHealth=core.health=50000f;
        arc.math.Mathf.rand.setSeed(9000+kind);
        var u=Vars.content.unit(kind).create(Team.crux);
        u.set(632f,522f);
        u.id=id;
        u.rotation=157f;
        prepare(u);
        routes++;
        mismatch=null;
        boolean failed=false;
        for(int t=1;t<=duration;t++){
            Time.delta=1f;
            Mathf.rand.setSeed(7000+t);
            Time.update();
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            u.update();
            ticks++;
            check("x",in.readFloat(),u.x);
            check("y",in.readFloat(),u.y);
            check("vx",in.readFloat(),u.vel.x);
            check("vy",in.readFloat(),u.vel.y);
            check("angle",in.readFloat(),u.rotation);
            check("health",in.readFloat(),core.health);
            int n=in.readUnsignedShort();
            if(n!=Groups.bullet.size() && mismatch==null)
                mismatch="count Oxide="+n+" JAR="+Groups.bullet.size();
            launches+=Groups.bullet.size();
            for(int j=0;j<n;j++){
                if(j>=Groups.bullet.size()){in.skipNBytes(26);continue;}
                var b=Groups.bullet.index(j);
                int bullet=in.readShort();
                if(bullet!=b.type.id && mismatch==null)mismatch="bullet Oxide="+bullet+" JAR="+b.type.id;
                check("shot x",in.readFloat(),b.x);
                check("shot y",in.readFloat(),b.y);
                check("shot vx",in.readFloat(),b.vel.x);
                check("shot vy",in.readFloat(),b.vel.y);
                check("shot damage",in.readFloat(),b.damage);
                check("shot life",in.readFloat(),b.lifetime);
            }
            var spawned=new java.util.ArrayList<Unit>();
            for(var m:Groups.unit)if(m!=u)spawned.add(m);
            int carriers=in.readUnsignedByte();
            if(carriers!=spawned.size() && mismatch==null)
                mismatch="missile count Oxide="+carriers+" JAR="+spawned.size();
            missiles+=spawned.size();
            for(int j=0;j<carriers;j++){
                if(j>=spawned.size()){in.skipNBytes(26);continue;}
                var m=spawned.get(j);
                int type=in.readShort();
                // Match the entity id before the tail of the group updates.
                // Flight wobble is a function of id and the simulation clock.
                int original=m.id;
                m.id=in.readInt();
                m.update();
                m.id=original;
                if(type!=m.type.id && mismatch==null)mismatch="missile type Oxide="+type+" JAR="+m.type.id;
                check("missile x",in.readFloat(),m.x);
                check("missile y",in.readFloat(),m.y);
                check("missile heading",in.readFloat(),m.rotation);
                check("missile vx",in.readFloat(),m.vel.x);
                check("missile vy",in.readFloat(),m.vel.y);
            }
            for(var m:spawned)m.remove();
            if(mismatch!=null && !failed){
                System.err.println(u.type+" t="+t+" "+mismatch);
                failed=true;
                errors++;
            }
            Groups.isClearing=true;
            Groups.bullet.clear();
            Groups.isClearing=false;
        }
        u.remove();
        Groups.unit.clear();
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(128,128);
        Vars.collisions=new EntityCollisions();
        Vars.fogControl=new FogControl();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-250,-250,1600,1600);
        var file=Path.of(args[0],"wave-live-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
            while(in.available()>0)trace(in);
        }
        try(var in=new DataInputStream(Files.newInputStream(Path.of(args[0],"naval-emp.bin")))){
            while(in.available()>0)emp(in);
        }
        if(errors!=0)throw new AssertionError(errors+" routes differ out of "+routes);
        System.out.println("OK mobile volleys build="+Version.buildString()+" routes="+routes+" ticks="+ticks+" launches="+launches+" missiles="+missiles+" emp="+naval);
    }
}
