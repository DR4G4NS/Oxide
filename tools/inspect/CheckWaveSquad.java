import arc.Core;
import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.ai.types.*;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.game.FogControl;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.UnitPayload;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Compare live wave controllers together with their support, missiles and cargo.
 * The allied leader follows a prescribed path and leaves between target scans. */
public final class CheckWaveSquad {
    static int routes, ticks, carriers, damage, heals, drops, errors;
    static String diff;
    static java.lang.reflect.Field target;
    static void check(String key, float rust, float jar) {
        if (diff == null && !(Math.abs(rust - jar) <= 0.0005f))
            diff = key + " Rust=" + rust + " JAR=" + jar;
    }
    static void body(DataInputStream in, String label, Unit u) throws IOException {
        check(label+" x", in.readFloat(), u.x);
        check(label+" y", in.readFloat(), u.y);
        check(label+" vx", in.readFloat(), u.vel.x);
        check(label+" vy", in.readFloat(), u.vel.y);
        check(label+" angle", in.readFloat(), u.rotation);
    }
    static void trace(DataInputStream in) throws Exception {
        int kind=in.readShort(), scenario=in.readUnsignedByte(), id=in.readInt();
        int escortKind=in.readShort(), escortId=in.readInt(), duration=in.readInt();
        Groups.clear();
        CheckMarch.numberBullets();
        // Wobble and leader references use entity IDs. Allocate the same
        // IDs at insertion, preserving the JAR's index for unit death.
        var numbered=new mindustry.entities.EntityGroup<Unit>(Unit.class,true,true,
            (value,index)->((Unit)value).setIndex__unit(index)){
            int next=id;
            @Override public int addIndex(Unit m){
                m.id=next++;
                return super.addIndex(m);
            }
        };
        Groups.unit=numbered;
        Groups.unit.resize(-250,-250,1400,1400);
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
        var lightning=mindustry.entities.Lightning.class.getDeclaredField("lastSeed");
        lightning.setAccessible(true);
        lightning.setInt(null,0);
        for(int y=0;y<96;y++)for(int x=0;x<96;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,kind==30?22:33,0,0));
        var tile=Vars.world.tile(62,46);
        tile.setBlock(mindustry.content.Blocks.coreShard,Team.sharded,0);
        var core=(CoreBuild)tile.build;
        core.health=core.maxHealth=50000;
        Vars.state.teams.registerCore(core);
        Vars.indexer.addIndex(tile);
        CheckPathfinder.pack();
        Mathf.rand.setSeed(1100+kind);
        var u=Vars.content.unit(kind).create(Team.crux);
        u.set(scenario==3?446f:240f,scenario==3?375f:314f);
        u.id=id;
        u.rotation=35;
        u.add();
        u.updateLastPosition();
        Unit ally=null;
        if(escortKind>=0){
            ally=Vars.content.unit(escortKind).create(Team.crux);
            ally.id=escortId;
            ally.set(274,329);
            ally.add();
            ally.controller(new LogicAI());
            ally.health=115f;
        }
        if(scenario==3){
            numbered.next++; // ID reserved before loading into the hold
            Unit passenger=Vars.content.unit(0).create(Team.crux);
            ((Payloadc)u).addPayload(new UnitPayload(passenger));
        }
        var field=Vars.pathfinder.getField(u.team,u.type.flowfieldPathType,Pathfinder.fieldCore);
        var preload=Pathfinder.class.getDeclaredMethod("preloadPath",Pathfinder.Flowfield.class);
        preload.setAccessible(true);
        preload.invoke(Vars.pathfinder,field);
        Time.setInternalTime(240);
        Time.time=240;
        routes++;
        diff=null;
        boolean gone=false,failed=false;
        for(int tick=1;tick<=duration;tick++){
            float last=core.health, before=ally==null?0:ally.health;
            Time.delta=1f;
            Mathf.rand.setSeed(9000+tick);
            if(ally!=null){
                if(tick==137){ ally.remove(); ally=null; }
                else ally.set(274+tick*0.7f,329+Math.abs(tick-64)*0.5f);
            }
            if(in.readBoolean()){
                gone=true;
                u.dead=true;
                u.remove();
            }
            check("next entity",in.readInt(),numbered.next);
            Time.update();
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            if(!gone)u.update();
            var live=new ArrayList<Unit>();
            Unit passenger=null;
            for(var m:Groups.unit){
                if(m.isMissile() && !m.dead)live.add(m);
                if(scenario==3 && m.type.id==0)passenger=m;
            }
            for(var m:live)m.update();
            Groups.bullet.updatePhysics();
            Groups.bullet.update();
            Groups.bullet.collide();
            // Quell's second stage can join after the unit pass.
            live.clear();
            for(var m:Groups.unit)if(m.isMissile() && !m.dead)live.add(m);
            live.sort(Comparator.comparingInt(m->m.id));
            ticks++;
            if(!gone){
                body(in,"ship",u);
                String sync=CheckUnitFocus.compare(in,u,tick);
                if(diff==null)diff=sync;
                var ai=(AIController)u.controller();
                check("target",in.readInt(),CheckWaveAI.key((Teamc)target.get(ai)));
                check("following",in.readInt(),ai instanceof FlyingFollowAI f?CheckWaveAI.key(f.following):-1);
                check("hold",in.readUnsignedByte(),u instanceof Payloadc p?p.payloads().size:0);
            }
            check("core",in.readFloat(),core.health);
            check("ally",in.readFloat(),ally==null?-1:ally.health);
            if(core.health<last)damage++;
            if(ally!=null && ally.health>before)heals++;
            check("bullets",in.readInt(),Groups.bullet.size());
            if(in.readBoolean()){
                if(passenger==null){
                    if(diff==null)diff="missing passenger";
                    in.skipNBytes(12);
                }else{
                    check("unloaded x",in.readFloat(),passenger.x);
                    check("unloaded y",in.readFloat(),passenger.y);
                    check("unloaded angle",in.readFloat(),passenger.rotation);
                    drops++;
                }
            }else if(passenger!=null && diff==null)diff="early passenger";
            int count=in.readUnsignedByte();
            check("carriers",count,live.size());
            carriers+=live.size();
            for(int i=0;i<count;i++){
                if(i>=live.size()){in.skipNBytes(26);continue;}
                var m=live.get(i);
                check("id",in.readInt(),m.id);
                check("type",in.readShort(),m.type.id);
                body(in,"missile",m);
            }
            if(diff!=null && !failed){
                errors++;
                failed=true;
                System.err.println(u.type+" scenario="+scenario+" step="+tick+" "+diff);
            }
        }
    }
    static void shore(DataInputStream in) throws Exception {
        for(int i=0;i<7;i++){
            int floor=in.readShort(), block=in.readShort(), team=in.readUnsignedByte();
            Groups.clear();
            CheckMarch.numberBullets();
            Vars.state=new GameState();
            Vars.indexer=new BlockIndexer();
            Time.clear();
            Time.setInternalTime(0);
            Time.time=0;
            for(int y=0;y<40;y++)for(int x=0;x<40;x++)
                Vars.world.tiles.set(x,y,new Tile(x,y,x==16 && y==16?floor:22,0,0));
            var tile=Vars.world.tile(16,16);
            if(block!=0){
                tile.setBlock(Vars.content.block(block),Team.get(team),0);
                Vars.indexer.addIndex(tile);
            }
            Time.delta=1;
            var shot=Vars.content.bullet(52).create(null,Team.crux,122.5f,128,0);
            for(int tick=1;tick<=12;tick++){
                Time.update();
                Groups.bullet.updatePhysics();
                Groups.bullet.update();
                Groups.bullet.collide();
                boolean live=in.readBoolean();
                float health=in.readFloat(), expected=tile.build==null?-1:tile.build.health;
                if(shot.isAdded()!=live || health!=expected)
                    throw new AssertionError("floor="+floor+" block="+block+" team="+team+" tick="+tick
                        +" live="+live+"/"+shot.isAdded()+" hp="+health+"/"+expected);
            }
        }
    }
    public static void main(String[] args) throws Exception {
        Version.init();
        CheckPathfinder.init(96,96);
        Vars.collisions=new EntityCollisions();
        Vars.fogControl=new FogControl();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-250,-250,1400,1400);
        target=AIController.class.getDeclaredField("target");
        target.setAccessible(true);
        var file=Path.of(args[0],"formations-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
            for(int i=0;i<18;i++)trace(in);
            shore(in);
            if(in.read()!=-1)throw new AssertionError("unexpected trailing squad trace");
        }
        if(errors!=0)throw new AssertionError(errors+" formation routes differ");
        System.out.println("OK formations build="+Version.buildString()+" routes="+routes+" ticks="+ticks
            +" missiles="+carriers+" damage="+damage+" heals="+heals+" unloaded="+drops+" shoreline=84 sync="+CheckUnitFocus.samples);
    }
}
