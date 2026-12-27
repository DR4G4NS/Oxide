import arc.math.*;
import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.LAccess;
import mindustry.world.blocks.defense.ForceProjector.ForceBuild;

/** Compare projector state to actual building updates, including hits on
 * shared shield boundaries and the consumer clocks across a full reload. */
public final class CheckForce {
    static final LAccess[] sensors={LAccess.efficiency,LAccess.heat,LAccess.shield,LAccess.range,
        LAccess.timescale,LAccess.progress,LAccess.ammo,LAccess.totalItems,LAccess.totalLiquids,LAccess.totalPower};
    static int cases,ticks,absorbed,blasts,broken,residual,snapshots,reloads;
    static int errors;
    static final HashSet<String> seen=new HashSet<>();
    static String label;
    static void mismatch(String what,Object rust,Object actual){
        if(seen.add(what)&&++errors<=60)System.err.println(label+" "+what+" Rust="+rust+" JAR="+actual);
    }
    static void same(String what,float rust,float actual){
        if(Float.floatToIntBits(rust)!=Float.floatToIntBits(actual))mismatch(what,rust,actual);
    }
    static ForceBuild place(int pos){
        var tile=Vars.world.tile(pos);
        tile.setAir();
        tile.setBlock(Vars.content.block(249),Team.sharded,0);
        tile.build.updateProximity();
        return (ForceBuild)tile.build;
    }
    static void supply(DataInputStream in,ForceBuild b)throws Exception{
        b.power.status=in.readFloat();
        b.enabled=in.readBoolean();
        if(in.readBoolean())b.applyBoost(1.75f,4f);
        if(in.readBoolean()){
            var phase=Vars.content.item(11);
            int added=0;
            for(int i=0;i<5;i++)if(b.acceptItem(b,phase)){
                b.handleItem(b,phase);
                added++;
            }
            same("phase accepted",in.readInt(),added);
        }
        int id=in.readShort();
        if(id>=0){
            var liquid=Vars.content.liquid(id);
            var offer=in.readFloat();
            float amount=b.acceptLiquid(b,liquid)?Math.min(offer,b.block.liquidCapacity-b.liquids.get(liquid)):0f;
            same("coolant accepted",in.readFloat(),amount);
            if(amount>0)b.handleLiquid(b,liquid,amount);
        }
    }
    static void barrage(DataInputStream in,ForceBuild[] shields)throws Exception{
        Groups.isClearing=true;
        Groups.bullet.clear();
        Groups.isClearing=false;
        Groups.bullet.tree().clear();
        var shots=new Bullet[in.readUnsignedByte()];
        for(int i=0;i<shots.length;i++){
            var b=shots[i]=Bullet.create();
            b.type=Vars.content.bullet(in.readShort());
            b.team=Team.get(in.readUnsignedByte());
            b.damage=in.readFloat();
            b.hitSize=b.type.hitSize;
            b.buildingDamageMultiplier=b.type.buildingDamageMultiplier;
            b.set(in.readFloat(),in.readFloat());
            b.lifetime=b.type.lifetime;
            // Replayed beams are already initialized. Only a live round can
            // be absorbed and run its despawn and removal callbacks.
            if(b.type.absorbable)b.add();
            else Groups.bullet.add(b);
        }
        Groups.bullet.updatePhysics();
        for(var b:shields)b.update();
        for(var s:shots){
            if(in.readBoolean()!=s.absorbed)mismatch("bullet "+s.type.id,!s.absorbed,s.absorbed);
            if(s.absorbed)absorbed++;
        }
        if(in.readBoolean()){
            Team team=Team.get(in.readUnsignedByte());
            float x=in.readFloat(),y=in.readFloat(),damage=in.readFloat();
            boolean blocked=false;
            for(var b:shields)if(b.team!=team&&b.absorbExplosion(x,y,damage)){
                blocked=true;
                blasts++;
                break;
            }
            if(in.readBoolean()!=blocked)mismatch("blast",!blocked,blocked);
        }
    }
    static ForceBuild compare(DataInputStream in,ForceBuild b,int tick)throws Exception{
        if(b.broken)broken++;
        if(b.buildup<0)residual++;
        for(var sensor:sensors)same(sensor.name(),in.readFloat(),(float)b.sense(sensor));
        var rust=in.readNBytes(in.readUnsignedShort());
        var out=new ByteArrayOutputStream();
        b.writeSync(new Writes(new DataOutputStream(out)));
        byte[] jar=out.toByteArray();
        if(!Arrays.equals(rust,jar))mismatch("sync",HexFormat.of().formatHex(rust),HexFormat.of().formatHex(jar));
        if(tick%120==0){
            var body=new DataInputStream(new ByteArrayInputStream(rust));
            if(tick==1200){
                b=place(b.pos());
                b.readAll(new Reads(body),b.version());
                reloads++;
            }else b.readSync(new Reads(body),b.version());
            if(body.available()!=0)throw new AssertionError(label+" unread body");
            snapshots++;
        }
        return b;
    }
    static void scenario(DataInputStream in)throws Exception{
        Groups.clear();
        Vars.world.resize(40,40).fill();
        Groups.resize(-250,-250,820,820);
        Time.time=0;
        Time.setInternalTime(0);
        var shields=new ForceBuild[in.readUnsignedByte()];
        for(int i=0;i<shields.length;i++)shields[i]=place(in.readInt());
        Mathf.rand.setSeed(242);
        seen.clear();
        for(int tick=1;tick<=2400;tick++){
            label="case="+cases+" tick="+tick;
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            Vars.state.updateId++;
            Team.sharded.rules().cheat=in.readBoolean();
            for(var b:shields)supply(in,b);
            barrage(in,shields);
            for(int i=0;i<shields.length;i++)shields[i]=compare(in,shields[i],tick);
            long rust=in.readLong(),actual=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong();
            if(rust!=actual)mismatch("random",rust,actual);
            ticks++;
        }
        shields[0].radscl=1f;
        shields[0].broken=false;
        var unit=Vars.content.unit(15).create(Team.sharded);
        unit.set(96f,160f);
        unit.add();
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        mindustry.entities.Damage.damage(Team.crux,96f,160f,8f,in.readFloat(),false,true,false);
        same("splash health",in.readFloat(),unit.health);
        same("splash shield",in.readFloat(),shields[0].buildup);
        cases++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"force.bin"))))){
            while(in.available()>0)scenario(in);
        }
        if(errors!=0)throw new AssertionError("force mismatches "+errors);
        System.out.printf("OK force build=%s cases=%d ticks=%d absorbed=%d blasts=%d broken=%d residual=%d snapshots=%d reloads=%d%n",
            Version.buildString(),cases,ticks,absorbed,blasts,broken,residual,snapshots,reloads);
    }
}
