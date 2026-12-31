import arc.math.Mathf;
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
import mindustry.world.blocks.units.RepairTurret;
import mindustry.world.blocks.units.RepairTurret.RepairPointBuild;
import mindustry.world.blocks.units.RepairTower.RepairTowerBuild;

/** Feed fixed unit movements and damage into stock buildings, including
 * changes of coolant, power, target order and time scale. */
public final class CheckRepairStations {
    static final LAccess[] sensors={LAccess.efficiency,LAccess.range,LAccess.timescale,LAccess.rotation,
        LAccess.totalLiquids,LAccess.liquidCapacity,LAccess.totalPower};
    static int cases,ticks,bodies,healed,builds,active,cooled,partial,targets,reads;
    static void same(String key,float expected,float actual){CheckForce.same(key,expected,actual);}

    static void supply(DataInputStream in,Building b)throws IOException{
        b.power.status=in.readFloat();
        if(in.readBoolean())b.applyBoost(1.75f,4f);
        b.enabled=in.readBoolean();
        b.healSuppressionTime=in.readBoolean()?Time.time:-1f;
        int id=in.readShort();
        if(id<0)return;
        var fluid=Vars.content.liquid(id);
        float offer=in.readFloat();
        float accepted=b.acceptLiquid(b,fluid)?Math.max(0,Math.min(offer,b.block.liquidCapacity-b.liquids.get(fluid))):0;
        if(accepted>0)b.handleLiquid(b,fluid,accepted);
        same("accepted",in.readFloat(),accepted);
    }

    static void check(DataInputStream in,Building b,int tick)throws Exception{
        int size;
        if(b instanceof RepairPointBuild gun){
            same("strength",in.readFloat(),gun.strength);
            same("progress",in.readFloat(),0);
            same("timer",in.readFloat(),gun.timer.getTimes()[((RepairTurret)gun.block).timerTarget]);
            size=gun.target==null?0:1;
        }else{
            var tower=(RepairTowerBuild)b;
            same("warmup",in.readFloat(),tower.warmup);
            same("time",in.readFloat(),tower.totalProgress);
            same("refresh",in.readFloat(),tower.refresh);
            size=tower.targets.size;
        }
        same("efficiency",in.readFloat(),b.efficiency);
        same("potential",in.readFloat(),b.potentialEfficiency);
        same("optional",in.readFloat(),b.optionalEfficiency);
        same("strategic target",in.readBoolean()?1:0,b.status()!=mindustry.world.meta.BlockStatus.noInput?1:0);
        same("supplied",in.readBoolean()?1:0,b.shouldConsumePower?1:0);
        boolean load=b.enabled && b.shouldConsumePower && b.block.consPower.requestedPower(b)>0;
        same("power",in.readBoolean()?1:0,load?1:0);
        int count=in.readUnsignedByte();
        same("targets",count,size);
        for(int i=0;i<count;i++){
            int id=i>=size?-1:b instanceof RepairPointBuild p?p.target.id:((RepairTowerBuild)b).targets.get(i).id;
            same("lock "+i,in.readInt(),id);
        }
        for(int id:new int[]{0,3,7})same("liquid "+id,in.readFloat(),
            b.liquids==null?0:b.liquids.get(Vars.content.liquid(id)));
        for(var sensor:sensors)same(sensor.name(),in.readFloat(),(float)b.sense(sensor));
        var expected=in.readNBytes(in.readUnsignedShort());
        var bytes=new ByteArrayOutputStream();
        b.writeSync(new Writes(new DataOutputStream(bytes)));
        if(!Arrays.equals(bytes.toByteArray(),expected))
            CheckForce.mismatch("sync",Arrays.toString(expected),Arrays.toString(bytes.toByteArray()));
        if(tick%120==0){
            var source=new DataInputStream(new ByteArrayInputStream(expected));
            var copy=b.block.newBuilding().create(b.block,b.team);
            copy.tile=b.tile;
            copy.readAll(new Reads(source),b.version());
            if(source.available()!=0)throw new AssertionError("unread building tail "+b.block);
            if(copy instanceof RepairPointBuild p)same("saved rotation",p.rotation,((RepairPointBuild)b).rotation);
            if(b.liquids!=null)for(var fluid:Vars.content.liquids())
                same("saved "+fluid.name,copy.liquids.get(fluid),b.liquids.get(fluid));
            reads++;
        }
        builds++;
        targets+=size;
        if(size>0)active++;
        if(b.block.id==385 && b.optionalEfficiency>0)cooled++;
        if(b.efficiency>0 && b.efficiency<1)partial++;
    }

    static void run(DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        Vars.world.resize(40,40).fill();
        Groups.resize(-48,-48,416,416);
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=false;
        Team.sharded.rules().cheat=false;
        CheckForce.seen.clear();
        var stations=new Building[3];
        Mathf.rand.setSeed(in.readLong());
        for(int i=0;i<stations.length;i++){
            var tile=Vars.world.tile(in.readInt());
            tile.setBlock(Vars.content.block(in.readShort()),Team.sharded,0);
            tile.build.updateProximity();
            stations[i]=tile.build;
        }
        Unit[] units=new Unit[in.readUnsignedByte()];
        float[] before=new float[units.length];
        for(int i=0;i<units.length;i++){
            var u=units[i]=Vars.content.unit(in.readShort()).create(Team.get(in.readUnsignedByte()));
            u.id=700+i;
            u.set(160f,160f);
            u.add();
        }
        for(int tick=1;tick<=960;tick++){
            String label="case="+cases+" tick="+tick;
            CheckForce.label=label;
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            Vars.state.tick=Time.time;
            Time.setInternalTime(Time.time);
            Vars.state.updateId++;
            Team.sharded.rules().cheat=in.readBoolean();
            for(int i=0;i<units.length;i++){
                units[i].set(in.readFloat(),in.readFloat());
                before[i]=units[i].health=in.readFloat();
            }
            Vars.state.teams.updateTeamStats();
            for(var b:stations)supply(in,b);
            Groups.build.update();
            for(int i=0;i<units.length;i++){
                bodies++;
                same("unit "+i,in.readFloat(),units[i].health);
                if(before[i]<units[i].health)healed++;
            }
            for(var b:stations){
                CheckForce.label=label+" "+b.block.name;
                check(in,b,tick);
            }
            ticks++;
        }
        cases++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"stations.bin"))))){
            for(int i=0;i<8;i++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing station data");
        }
        if(CheckForce.errors!=0)throw new AssertionError("station mismatches "+CheckForce.errors);
        System.out.printf("OK repair stations build=%s cases=%d ticks=%d bodies=%d healed=%d builds=%d active=%d cooled=%d partial=%d targets=%d reads=%d%n",
            Version.buildString(),cases,ticks,bodies,healed,builds,active,cooled,partial,targets,reads);
    }
}
