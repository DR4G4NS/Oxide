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
import mindustry.world.blocks.defense.ShockwaveTower.ShockwaveTowerBuild;

/** Compare a tower's entire charge, idle and firing cycle with real groups,
 * including partial cyanogen, power cuts, reloads and the scan interval. */
public final class CheckShockwave {
    static int cases,ticks,shots,removed,reduced,waves,large,snapshots,reloads;
    static void same(String key,float expected,float actual){
        CheckForce.same(key,expected,actual);
    }
    static ShockwaveTowerBuild place(){
        var tile=Vars.world.tile(20,20);
        tile.setAir();
        tile.setBlock(Vars.content.block(254),Team.sharded,0);
        tile.build.updateProximity();
        return (ShockwaveTowerBuild)tile.build;
    }
    static void shotGroup(DataInputStream in,ShockwaveTowerBuild tower)throws Exception{
        Groups.isClearing=true;
        Groups.bullet.clear();
        Groups.isClearing=false;
        var rounds=new Bullet[in.readUnsignedByte()];
        var initial=new float[rounds.length];
        for(int i=0;i<rounds.length;i++){
            var b=rounds[i]=Bullet.create();
            b.type=Vars.content.bullet(in.readShort());
            b.team=Team.get(in.readUnsignedByte());
            initial[i]=b.damage=in.readFloat();
            b.set(in.readFloat(),in.readFloat());
            b.hitSize=b.type.hitSize;
            b.lifetime=b.type.lifetime;
            b.buildingDamageMultiplier=b.type.buildingDamageMultiplier;
            b.add();
            shots++;
        }
        Groups.bullet.updatePhysics();
        tower.update();
        int affected=0;
        for(int i=0;i<rounds.length;i++){
            var b=rounds[i];
            same("shot "+b.type.id,in.readFloat(),b.isAdded()?b.damage:-1f);
            if(!b.isAdded()){removed++;affected++;}
            else if(b.damage<initial[i]){reduced++;affected++;}
        }
        if(affected>0)waves++;
        if(affected>20)large++;
    }
    static void run(DataInputStream in)throws Exception{
        Groups.clear();
        Vars.world.resize(40,40).fill();
        Groups.resize(-250,-250,820,820);
        Time.time=0;
        Time.setInternalTime(0);
        CheckForce.seen.clear();
        Mathf.rand.setSeed(in.readLong());
        var tower=place();
        for(int tick=1;tick<=1440;tick++){
            CheckForce.label="tower="+cases+" tick="+tick;
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            Vars.state.updateId++;
            tower.power.status=in.readFloat();
            Team.sharded.rules().cheat=in.readBoolean();
            tower.enabled=in.readBoolean();
            if(in.readBoolean())tower.applyBoost(1.75f,4f);
            int id=in.readShort();
            if(id>=0){
                var liquid=Vars.content.liquid(id);
                float offer=in.readFloat();
                float accepted=tower.acceptLiquid(tower,liquid)?
                    Math.min(tower.block.liquidCapacity-tower.liquids.get(liquid),offer):0f;
                if(accepted>0f)tower.handleLiquid(tower,liquid,accepted);
                same("admission",in.readFloat(),accepted);
            }
            shotGroup(in,tower);
            same("reload",in.readFloat(),tower.reloadCounter);
            same("warmup",in.readFloat(),tower.warmup());
            same("efficiency",in.readFloat(),tower.efficiency);
            same("potential",in.readFloat(),tower.potentialEfficiency);
            same("cyanogen",in.readFloat(),tower.liquids.get(Vars.content.liquid(10)));
            same("supplied",in.readBoolean()?1:0,tower.shouldConsumePower?1:0);
            same("demand",in.readBoolean()?1:0,tower.enabled && tower.shouldConsumePower && tower.shouldConsume()?1:0);
            for(var sensor:CheckForce.sensors)same(sensor.name(),in.readFloat(),(float)tower.sense(sensor));
            var expected=in.readNBytes(in.readUnsignedShort());
            var bytes=new ByteArrayOutputStream();
            tower.writeSync(new Writes(new DataOutputStream(bytes)));
            if(!Arrays.equals(bytes.toByteArray(),expected)){
                var hex=HexFormat.of();
                CheckForce.mismatch("sync",hex.formatHex(expected),hex.formatHex(bytes.toByteArray()));
            }
            if(tick%120==0){
                var body=new DataInputStream(new ByteArrayInputStream(expected));
                if(tick==720){
                    tower=place();
                    tower.readAll(new Reads(body),tower.version());
                    reloads++;
                }else tower.readSync(new Reads(body),tower.version());
                if(body.available()!=0)throw new AssertionError("unread tower body");
                snapshots++;
            }
            if(in.readLong()!=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong())same("random",1,0);
            ticks++;
        }
        cases++;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"shockwave.bin"))))){
            for(int i=0;i<12;i++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing shockwave data");
        }
        if(CheckForce.errors!=0)throw new AssertionError("shockwave mismatches "+CheckForce.errors);
        System.out.printf("OK shockwave build=%s cases=%d ticks=%d shots=%d removed=%d reduced=%d waves=%d large=%d snapshots=%d reloads=%d%n",
            Version.buildString(),cases,ticks,shots,removed,reduced,waves,large,snapshots,reloads);
    }
}
