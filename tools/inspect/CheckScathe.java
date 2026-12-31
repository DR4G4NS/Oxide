import arc.Core;
import arc.math.*;
import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.content.UnitTypes;
import mindustry.world.blocks.payloads.BuildPayload;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;

/** Replay Scathe with live MissileAI, TimedKill, proximity and death
 * weapons. Check the next reload and the entire turret writeSync body. */
public final class CheckScathe {
    static int cases,ticks,launches,missiles,splits,bullets,bodies,errors,ammo,tick;
    static DataInputStream in;
    static int nextId;
    static final Set<String> seen=new HashSet<>();
    static void difference(String key,Object rust,Object jar){
        errors++;
        if(seen.add(cases+" "+key)&&seen.size()<90){
            System.err.println("case="+cases+" ammo="+ammo+" tick="+tick+" "+key+" Rust="+rust+" JAR="+jar);
        }
    }
    static void same(String key,int rust,int jar){if(rust!=jar)difference(key,rust,jar);}
    static void values(String key,float... actual)throws Exception{
        for(int i=0;i<actual.length;i++){
            float rust=in.readFloat();
            if(!(Math.abs(rust-actual[i])<=0.0006f))difference(key+i,rust,actual[i]);
        }
    }
    static void run(boolean moving)throws Exception{
        cases++;nextId=3000100;
        int item=in.readShort();ammo=in.readShort();
        var tile=Vars.world.tile(64,96);
        TurretBuild t;
        Unit carrier=null;
        Vars.state.rules.unitPayloadUpdate=moving;
        if(moving){
            var hold=new BuildPayload(Vars.content.block(374),Team.sharded);
            t=(TurretBuild)hold.build;
            carrier=UnitTypes.oct.create(Team.sharded);
            if(!((Payloadc)carrier).canPickupPayload(hold) || !t.canPickup())throw new AssertionError("capacity");
            ((Payloadc)carrier).addPayload(hold);
        }else{
            tile.setBlock(Vars.content.block(374),Team.sharded,0);
            t=(TurretBuild)tile.build;
            t.placed();
        }
        t.health=320;
        var victim=UnitTypes.dagger.create(Team.crux);
        victim.set(t.x+175,t.y);
        victim.id=43;victim.add();victim.updateLastPosition();
        victim.health=100000;victim.shield=9;
        Time.clear();Time.time=240;Time.setInternalTime(240);
        Mathf.rand.setSeed(1111);
        var lightning=mindustry.entities.Lightning.class.getDeclaredField("lastSeed");
        lightning.setAccessible(true);lightning.setInt(null,0);
        for(tick=1;tick<=2200;tick++){
            ticks++;
            Time.update();
            victim.set(in.readFloat(),in.readFloat());
            victim.updateLastPosition();victim.vel.setZero();victim.deltaX=victim.deltaY=0;
            same("next ID",in.readInt(),nextId);
            var it=Vars.content.item(item);
            while(t.acceptItem(t,it))t.handleItem(t,it);
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            if(moving){
                carrier.set(in.readFloat(),in.readFloat());
                carrier.vel.setZero();
                carrier.update();
            }else{
                t.updateConsumption();
                t.updateTile();
            }
            var active=new ArrayList<Unit>();
            for(var u:Groups.unit)if(u!=victim)active.add(u);
            for(var u:active)u.update();
            Groups.bullet.updatePhysics();Groups.bullet.update();Groups.bullet.collide();
            values("turret",t.rotation,t.reloadCounter,t.shootWarmup,t.targetPos.x,t.targetPos.y,victim.health,victim.shield);
            same("shots",in.readInt(),t.totalShots);
            active.clear();
            for(var u:Groups.unit)if(u!=victim&&!u.dead)active.add(u);
            active.sort(Comparator.comparingInt(u->u.id));
            int mc=in.readUnsignedShort();
            same("missiles",mc,active.size());
            for(int i=0;i<mc;i++){
                int id=in.readInt(),type=in.readShort();
                if(i>=active.size()){in.skipNBytes(28);continue;}
                var m=active.get(i);
                same("id",id,m.id);same("type",type,m.type.id);
                values("missile",m.x,m.y,m.rotation,m.vel.x,m.vel.y,((TimedKillc)m).time(),m.health);
                missiles++;if(type==68)splits++;
            }
            int bc=in.readUnsignedShort();
            same("bullets",bc,Groups.bullet.size());
            for(int i=0;i<bc;i++){
                int type=in.readShort();
                if(i>=Groups.bullet.size()){in.skipNBytes(20);continue;}
                var b=Groups.bullet.index(i);
                same("bullet",type,b.type.id);
                values("motion",b.x,b.y,b.vel.x,b.vel.y,b.time);
                bullets++;
            }
            long rust=in.readLong(),actual=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong();
            if(rust!=actual)difference("RNG",rust,actual);
            if(tick%90==0||tick==1){
                var expected=in.readNBytes(in.readInt());
                var raw=new ByteArrayOutputStream();
                t.writeSync(Writes.get(new DataOutputStream(raw)));
                if(!Arrays.equals(expected,raw.toByteArray()))
                    difference("sync",HexFormat.of().formatHex(expected),HexFormat.of().formatHex(raw.toByteArray()));
                bodies++;
            }
        }
        launches+=t.totalShots;
        Groups.isClearing=true;Groups.bullet.clear();Groups.unit.clear();Groups.isClearing=false;
        if(!moving)tile.setAir();
        for(var cell:Vars.world.tiles){
            if(mindustry.entities.Fires.get(cell)!=null)mindustry.entities.Fires.remove(cell);
            if(mindustry.entities.Puddles.get(cell)!=null)mindustry.entities.Puddles.get(cell).remove();
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        Vars.fogControl=new FogControl();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Vars.spawner=new WaveSpawner();
        Core.graphics=new arc.mock.MockGraphics();
        Vars.world.resize(240,192).fill();
        Groups.resize(-250,-250,2420,2036);
        // Oxide allocates unit IDs independently of bullets. Provide that
        // same initial condition for wobble before the entity enters Groups.
        for(int kind=65;kind<=68;kind++){
            var type=Vars.content.unit(kind);
            var factory=type.constructor;
            type.constructor=()->{
                var missile=factory.get();
                missile.id=nextId++;
                return missile;
            };
        }
        Vars.emptyTile=new mindustry.world.Tile(Short.MAX_VALUE-20,Short.MAX_VALUE-20);
        verify(args[0],false);
        verify(args[0],true);
    }
    static void verify(String dir,boolean moving)throws Exception{
        cases=ticks=launches=missiles=splits=bullets=bodies=errors=0;
        seen.clear();
        var path=Path.of(dir,(moving?"air-scathe-":"scathe-")+Version.buildString()+".bin");
        try(var data=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            in=data;
            for(int i=0;i<9;i++)run(moving);
            if(in.read()!=-1)throw new IOException("extra Scathe data");
        }
        if(errors!=0)throw new AssertionError(errors+" Scathe differences");
        if(moving && (ticks!=19800 || launches!=24 || missiles!=10872 || splits!=6701 ||
            bullets!=(Version.buildString().equals("160.9")?8351:8492) || bodies!=225))
            throw new AssertionError("airborne Scathe coverage");
        System.out.println("OK "+(moving?"air ":"")+"Scathe build="+Version.buildString()+" cases="+cases+" ticks="+ticks+
            " launches="+launches+" missiles="+missiles+" splits="+splits+" bullets="+bullets+" bodies="+bodies);
    }
}
