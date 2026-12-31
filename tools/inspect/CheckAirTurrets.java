import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.content.UnitTypes;
import mindustry.world.blocks.defense.turrets.*;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;
import mindustry.world.blocks.payloads.BuildPayload;

/** Autonomous ammunition, delayed rounds and targeting while Oct moves.
 * Only step the projectiles and the carrier. The victim stays stationary. */
public final class CheckAirTurrets {
    static final Map<String,Integer> errors=new TreeMap<>();
    static final Set<String> seen=new HashSet<>();
    static int block,ammo,tick,cases,ticks,shots,delayed,hits;
    static DataInputStream in;

    static void compare(String key,float rust,float actual){
        if(Math.abs(rust-actual)<=0.0006f)return;
        errors.merge(key,1,Integer::sum);
        if(seen.add(ammo+"/"+key))System.err.println(block+"/"+ammo+" t="+tick+" "+key+" Rust="+rust+" JAR="+actual);
    }

    static void check(String key,float actual)throws IOException{compare(key,in.readFloat(),actual);}

    static void run() throws Exception{
        block=in.readShort();
        int item=in.readShort(),liquid=in.readShort();
        ammo=in.readShort();
        int fuel=in.readShort();
        Vars.state=new GameState();
        Vars.state.rules.unitPayloadUpdate=true;
        Vars.state.rules.unitCap=1000;
        Groups.init();
        Groups.resize(-250,-250,820,820);
        Vars.indexer=new BlockIndexer();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        var b=(Turret)Vars.content.block(block);
        var payload=new BuildPayload(b,Team.sharded);
        var t=(TurretBuild)payload.build;
        var carrier=UnitTypes.oct.create(Team.sharded);
        var hold=(Payloadc)carrier;
        for(var p:new BuildPayload[]{payload,CheckAirPower.load(410,0,0)}){
            if(!hold.canPickupPayload(p) || !p.build.canPickup())throw new AssertionError("capacity "+block);
            hold.addPayload(p);
        }
        var u=(b.targetGround?UnitTypes.dagger:UnitTypes.flare).create(Team.crux);
        u.set(182,120);
        u.id=43;
        u.add();
        u.updateLastPosition();
        u.health=100000;
        u.shield=9;
        Time.clear();
        Time.time=240;
        Time.setInternalTime(240);
        Mathf.rand.setSeed(1111);
        var bolt=mindustry.entities.Lightning.class.getDeclaredField("lastSeed");
        bolt.setAccessible(true);
        bolt.setInt(null,0);
        for(tick=1;tick<=256;tick++){
            Time.update();
            carrier.set(in.readFloat(),in.readFloat());
            carrier.vel.setZero();
            u.set(182,120);
            u.vel.setZero();
            u.updateLastPosition();
            u.deltaX=u.deltaY=0;
            if(item>=0){
                var it=Vars.content.item(item);
                while(t.acceptItem(t,it))t.handleItem(t,it);
            }
            CheckTurretHits.refill(t,liquid);
            CheckTurretHits.refill(t,fuel);
            if(b instanceof LaserTurret)CheckTurretHits.refill(t,3);
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            carrier.update();
            Groups.bullet.updatePhysics();
            Groups.bullet.update();
            Groups.bullet.collide();
            compare("lock",in.readBoolean()?1:0,t.target==null?0:1);
            check("angle",t.rotation);
            check("reload",t.reloadCounter);
            check("warmup",t.shootWarmup);
            check("eff",t.efficiency);
            check("potential",t.potentialEfficiency);
            check("aimX",t.targetPos.x);
            check("aimY",t.targetPos.y);
            check("health",u.health);
            check("shield",u.shield);
            compare("shots",in.readInt(),t.totalShots);
            compare("queued",in.readInt(),t.queuedBullets);
            compare("bodies",in.readInt(),Groups.bullet.size());
            if(t.queuedBullets>0)delayed++;
            ticks++;
        }
        shots+=t.totalShots;
        if(u.health<100000)hits++;
        for(var cell:Vars.world.tiles){
            if(mindustry.entities.Fires.get(cell)!=null)mindustry.entities.Fires.remove(cell);
            if(mindustry.entities.Puddles.get(cell)!=null)mindustry.entities.Puddles.get(cell).remove();
        }
        cases++;
    }

    public static void main(String[] args)throws Exception{
        CheckAirPower.init();
        var path=Path.of(args[0],"turret-flight-"+Version.buildString()+".bin");
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            in=stream;
            while(in.available()>0)run();
        }
        System.out.println("OK turret flight build="+Version.buildString()+" cases="+cases+" ticks="+ticks+
            " shots="+shots+" queued="+delayed+" hits="+hits);
        if(cases!=64 || ticks!=16384 || shots!=2507 || delayed!=958 || hits!=59 || !errors.isEmpty())throw new AssertionError("mobile gun "+errors);
    }
}
