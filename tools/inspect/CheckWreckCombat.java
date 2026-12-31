import arc.Core;
import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.BuildPayload;

/** Give two opposing squads stances only. The controllers acquire each
 * other and decide their movements while a third team's loaded Quad falls. */
public final class CheckWreckCombat {
    static final List<Integer> impacts=new ArrayList<>();
    static int gone,overlap,ties,absorbed;
    static int layout,tick,ticks,falling,moving,hurt,locks,triggers,rounds,projectiles;
    static final Set<String> errors=new LinkedHashSet<>();
    static void same(String key,float rust,float jar){
        if(Float.floatToIntBits(rust)!=Float.floatToIntBits(jar) && errors.add(layout+" "+key) && errors.size()<=100){
            System.err.printf("layout=%d tick=%d %s Oxide=%s JAR=%s%n",layout,tick,key,rust,jar);
        }
    }
    static void run(DataInputStream in,boolean contacts)throws Exception{
        if(contacts) CheckWreckContacts.reset();
        Groups.clear();
        Vars.world.setGenerating(true);
        Time.clear();
        var branch=mindustry.entities.Lightning.class.getDeclaredField("lastSeed");
        branch.setAccessible(true);
        branch.setInt(null,0);
        Vars.state=new GameState();
        var rules=Vars.state.rules;
        rules.pvp=true;
        rules.unitCap=1000;
        rules.waves=layout>=96;
        rules.unitPayloadsExplode=in.readBoolean();
        rules.damageExplosions=in.readBoolean();
        rules.unitCrashDamageMultiplier=1f;
        Vars.indexer=new BlockIndexer();
        Vars.controlPath=new ControlPathfinder();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Vars.emptyTile=Vars.world.tile(0,0);
        if(rules.waves){
            rules.waveTeam=Team.get((layout&4)==0?3:5);
            rules.dropZoneRadius=18;
            rules.spawns=arc.struct.Seq.with(new mindustry.game.SpawnGroup(Vars.content.unit(0)));
            int column=(layout&8)==0?16:25;
            Vars.world.tile(column,20).setOverlay(mindustry.content.Blocks.spawn);
            if((layout&2)!=0)Vars.world.tile(column+2,21).setOverlay(mindustry.content.Blocks.spawn);
            Vars.spawner.reset();
            if(!Vars.state.hasSpawns())throw new AssertionError("missing spawns");
        }
        impacts.clear();
        boolean delayed=in.readBoolean();
        var planes=new Unit[in.readUnsignedByte()];
        for(int i=0;i<planes.length;i++){
            var plane=planes[i]=Vars.content.unit(23).create(Team.get(3+i));
            plane.controller(new AIController(){@Override public void updateUnit(){}});
            plane.id=in.readInt();
            if(in.readUnsignedByte()!=plane.team.id)throw new AssertionError("team");
            var payload=new BuildPayload(Vars.content.block(in.readShort()),plane.team);
            plane.set(in.readFloat(),in.readFloat());
            float charge=in.readFloat();
            plane.elevation=in.readFloat();
            plane.shield=in.readFloat();
            plane.stack.set(Vars.content.item(14),26);
            if(payload.build.power!=null)payload.build.power.status=charge;
            else payload.build.items.add(Vars.content.item(14),20);
            payload.set(plane.x,plane.y,0f);
            ((Payloadc)plane).payloads().add(payload);
            if(i==0 || !delayed)plane.add();
        }
        var pilots=new Unit[in.readUnsignedByte()];
        for(int i=0;i<pilots.length;i++){
            int id=in.readInt();
            var unit=pilots[i]=Vars.content.unit(0).create(Team.get(in.readUnsignedByte()));
            unit.id=id;
            unit.set(in.readFloat(),in.readFloat());
            unit.rotation=in.readFloat();
            unit.health=8000f;
            unit.shield=in.readFloat();
            unit.add();
            unit.updateLastPosition();
            var ai=unit.command();
            ai.command(UnitCommand.moveCommand);
            ai.setStance(UnitStance.pursueTarget);
            ai.setStance(UnitStance.ram);
        }
        CheckPathfinder.pack();
        Vars.world.setGenerating(false);
        Time.time=1000;
        Time.setInternalTime(1000);
        Vars.state.teams.updateTeamStats();
        Mathf.rand.setSeed(in.readLong());
        if(contacts && (layout&4)!=0) Vars.unitPhysics.begin();
        if(planes.length==2 && !delayed)planes[1].kill();
        planes[0].kill();
        for(tick=1;tick<=96;tick++){
            if(tick==6 && delayed){
                if(contacts) CheckWreckContacts.beforeArrival();
                if(!planes[0].isAdded())throw new AssertionError("first aircraft already gone");
                planes[1].add();
                planes[1].kill();
            }
            if(contacts) Vars.unitPhysics.begin();
            arc.Events.fire(mindustry.game.EventType.Trigger.update);
            Vars.state.updateId++;
            Time.delta=1;
            Vars.state.teams.updateTeamStats();
            Time.update();
            Groups.bullet.updatePhysics();
            Groups.unit.updatePhysics();
            Groups.unit.update();
            CheckPathfinder.work();
            Groups.bullet.update();
            Groups.bullet.collide();
            int landings=in.readUnsignedByte();
            same("impacts",landings,impacts.size());
            gone+=impacts.size();
            if(impacts.size()==2)ties++;
            for(int i=0;i<landings;i++)
                same("impact "+i,in.readInt(),i<impacts.size()?impacts.get(i):-1);
            impacts.clear();
            int size=in.readUnsignedByte();
            same("unit count",size,Groups.unit.size());
            for(int i=0;i<size;i++)
                same("group "+i,in.readInt(),i<Groups.unit.size()?Groups.unit.index(i).id:-1);
            int pending=0;
            for(int i=0;i<planes.length;i++){
                var plane=planes[i];
                String k="wreck"+i+" ";
                boolean present=in.readBoolean();
                same(k+"present",present?1:0,plane.isAdded()?1:0);
                if(plane.isAdded())pending++;
                if(!present)continue;
                same(k+"x",in.readFloat(),plane.x);
                same(k+"y",in.readFloat(),plane.y);
                same(k+"vx",in.readFloat(),plane.vel.x);
                same(k+"vy",in.readFloat(),plane.vel.y);
                same(k+"elevation",in.readFloat(),plane.elevation);
                same(k+"health",in.readFloat(),plane.health);
                same(k+"shield",in.readFloat(),plane.shield);
            }
            ticks++;
            if(pending>0)falling++;
            if(pending==2)overlap++;
            for(int i=0;i<pilots.length;i++){
                var u=pilots[i];
                String k="pilot"+i+" ";
                same(k+"x",in.readFloat(),u.x);
                same(k+"y",in.readFloat(),u.y);
                same(k+"vx",in.readFloat(),u.vel.x);
                same(k+"vy",in.readFloat(),u.vel.y);
                same(k+"hp",in.readFloat(),u.health);
                same(k+"shield",in.readFloat(),u.shield);
                if(planes.length==2 && u.shield<30f)absorbed++;
                same(k+"heading",in.readFloat(),u.rotation);
                if(u.vel.x!=0||u.vel.y!=0)moving++;
                if(u.health<8000f)hurt++;
                for(var m:u.mounts){
                    int lock=m.target instanceof Unit other?other.id:-1;
                    same(k+"lock",in.readInt(),lock);
                    same(k+"shoot",in.readUnsignedByte(),m.shoot?1:0);
                    same(k+"shots",in.readInt(),m.totalShots);
                    same(k+"aim x",in.readFloat(),m.aimX);
                    same(k+"aim y",in.readFloat(),m.aimY);
                    same(k+"reload",in.readFloat(),m.reload);
                    same(k+"rotation",in.readFloat(),m.rotation);
                    if(lock!=-1)locks++;
                    if(m.shoot)triggers++;
                    if(tick==96)rounds+=m.totalShots;
                }
            }
            projectiles+=Groups.bullet.size();
            int count=in.readInt();
            same("projectiles",count,Groups.bullet.size());
            for(int i=0;i<count;i++){
                int type=in.readShort();
                float x=in.readFloat(),y=in.readFloat(),age=in.readFloat(),vx=in.readFloat(),vy=in.readFloat(),damage=in.readFloat();
                if(i>=Groups.bullet.size())continue;
                var b=Groups.bullet.index(i);
                same("bullet",type,b.type.id);
                same("bullet x",x,b.x);
                same("bullet y",y,b.y);
                same("age",age,b.time);
                same("vx",vx,b.vel.x);
                same("vy",vy,b.vel.y);
                same("damage",damage,b.damage);
            }
            long state=in.readLong();
            long actual=new arc.math.Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong();
            if(state!=actual && errors.add(layout+" random"))
                System.err.println("layout="+layout+" tick="+tick+" random Oxide="+state+" JAR="+actual);
        }
        for(var plane:planes)if(plane.isAdded() || Groups.unit.getByID(plane.id)!=null)
            throw new AssertionError("plane still present");
    }
    static void zones(Path dir)throws Exception{
        var file=dir.resolve("duel-zones-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
            for(layout=96;layout<128;layout++)run(in,false);
            if(in.read()!=-1)throw new AssertionError("trailing spawn combat");
        }
    }
    static void init()throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckPathfinder.init(40,40);
        Vars.collisions=new EntityCollisions();
        Vars.spawner=new WaveSpawner();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-250,-250,840,840);
        arc.Events.on(mindustry.game.EventType.UnitDestroyEvent.class,e->impacts.add(e.unit.id));
    }
    public static void main(String[] args)throws Exception{
        init();
        var file=Path.of(args[0],"duel-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
            for(layout=0;layout<96;layout++)run(in,false);
            if(in.read()!=-1)throw new AssertionError("trailing data");
        }

        zones(Path.of(args[0]));
        summary("wreck combat");
    }
    static void summary(String label){
        if(!errors.isEmpty())throw new AssertionError(errors.size()+" divergent properties");
        System.out.println("OK "+label+" build="+Version.buildString()+" ticks="+ticks+" falling="+falling+
            " moving="+moving+" hurt="+hurt+" locks="+locks+" triggers="+triggers+" fired="+rounds+" projectiles="+projectiles
            +" impacts="+gone+" overlapping="+overlap+" ties="+ties+" shielded="+absorbed);
    }
}
