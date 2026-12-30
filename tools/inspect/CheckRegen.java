import arc.math.*;
import arc.math.geom.Rect;
import arc.math.geom.QuadTree;
import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.defense.RegenProjector.RegenProjectorBuild;

/** Compare overlapping projector scans, pending repairs, consumption, sync
 * and fresh native reads against a live team building index. */
public final class CheckRegen {
    static int scans,cases,ticks,repairs,active,healing,boosted,partial,snapshots,reloads;
    static void same(String key,float expected,float actual){CheckForce.same(key,expected,actual);}
    static void flag(String key,DataInputStream in,boolean actual)throws IOException{
        if(in.readBoolean()!=actual)CheckForce.mismatch(key,!actual,actual);
    }
    static RegenProjectorBuild place(int key){
        var tile=Vars.world.tile(key);
        tile.setAir();
        tile.setBlock(Vars.content.block(253),Team.sharded,0);
        tile.build.updateProximity();
        return (RegenProjectorBuild)tile.build;
    }
    static void index(RegenProjectorBuild[] towers,Building[] targets){
        var data=Team.sharded.data();
        data.buildingTree=new QuadTree<>(new Rect(0,0,Vars.world.unitWidth(),Vars.world.unitHeight()));
        for(var t:towers){
            t.lastChange=-2;
            data.buildingTree.insert(t);
        }
        for(var b:targets)if(b.team==Team.sharded)data.buildingTree.insert(b);
    }
    static void supply(DataInputStream in,RegenProjectorBuild t)throws IOException{
        t.power.status=in.readFloat();
        if(in.readBoolean())t.applyBoost(1.75f,4f);
        t.enabled=in.readBoolean();
        t.healSuppressionTime=in.readBoolean()?Time.time:-1f;
        int id=in.readShort();
        if(id>=0){
            var liquid=Vars.content.liquid(id);
            float offer=in.readFloat();
            float accepted=t.acceptLiquid(t,liquid)?Math.min(t.block.liquidCapacity-t.liquids.get(liquid),offer):0f;
            if(accepted>0)t.handleLiquid(t,liquid,accepted);
            same("liquid admission",in.readFloat(),accepted);
        }
        id=in.readShort();
        if(id>=0){
            var item=Vars.content.item(id);
            boolean accepted=t.acceptItem(t,item);
            flag("item admission",in,accepted);
            if(accepted)t.handleItem(t,item);
        }
    }
    static void run(DataInputStream in)throws Exception{
        Groups.clear();
        Vars.world.resize(40,40).fill();
        Groups.resize(-250,-250,820,820);
        Time.time=0;
        Time.setInternalTime(0);
        CheckForce.seen.clear();
        long seed=in.readLong();
        var towers=new RegenProjectorBuild[in.readUnsignedByte()];
        var targets=new Building[in.readUnsignedByte()];
        var before=new float[targets.length];
        for(int i=0;i<towers.length;i++)towers[i]=place(in.readInt());
        for(int i=0;i<targets.length;i++){
            var cell=Vars.world.tile(in.readInt());
            cell.setBlock(Vars.content.block(in.readShort()),Team.get(in.readUnsignedByte()),0);
            targets[i]=cell.build;
        }
        index(towers,targets);
        for(var t:towers){
            t.updateTargets();
            if(t.targets.size!=in.readUnsignedByte())throw new AssertionError("scan size "+t.pos());
            for(var site:t.targets){
                if(site.pos()!=in.readInt())throw new AssertionError("scan order "+t.pos()+" case="+cases);
            }
            scans++;
        }
        Mathf.rand.setSeed(seed);
        for(int tick=1;tick<=1440;tick++){
            CheckForce.label="case="+cases+" tick="+tick;
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            Vars.state.updateId++;
            Team.sharded.rules().cheat=in.readBoolean();
            for(var t:towers)supply(in,t);
            for(int i=0;i<targets.length;i++){
                float health=in.readFloat();
                if(health>=0)targets[i].health=health;
                before[i]=targets[i].health;
            }
            for(var t:towers)t.update();
            for(int i=0;i<targets.length;i++){
                same("target "+i,in.readFloat(),targets[i].health);
                if(before[i]<targets[i].health)repairs++;
            }
            for(int i=0;i<towers.length;i++){
                var t=towers[i];
                CheckForce.label="case="+cases+" tick="+tick+" tower="+i;
                same("phase",in.readFloat(),t.optionalTimer);
                same("warmup",in.readFloat(),t.warmup());
                same("elapsed",in.readFloat(),t.totalProgress());
                same("efficiency",in.readFloat(),t.efficiency);
                same("potential",in.readFloat(),t.potentialEfficiency);
                same("optional",in.readFloat(),t.optionalEfficiency);
                same("hydrogen",in.readFloat(),t.liquids.get(Vars.content.liquid(8)));
                flag("supplied",in,t.shouldConsumePower);
                flag("demand",in,t.enabled && t.shouldConsumePower && t.shouldConsume());
                flag("repaired",in,t.didRegen);
                flag("found",in,t.anyTargets);
                if(t.anyTargets)active++;
                if(t.didRegen)healing++;
                if(t.optionalEfficiency>0)boosted++;
                if(t.efficiency>0&&t.efficiency<1)partial++;
                for(var sensor:CheckForce.sensors)same(sensor.name(),in.readFloat(),(float)t.sense(sensor));
                var expected=in.readNBytes(in.readUnsignedShort());
                var bytes=new ByteArrayOutputStream();
                t.writeSync(new Writes(new DataOutputStream(bytes)));
                if(!Arrays.equals(bytes.toByteArray(),expected)){
                    var hex=HexFormat.of();
                    CheckForce.mismatch("sync",hex.formatHex(expected),hex.formatHex(bytes.toByteArray()));
                }
                if(tick%120==0){
                    var body=new DataInputStream(new ByteArrayInputStream(expected));
                    if(tick==720){
                        t=towers[i]=place(t.pos());
                        t.readAll(new Reads(body),t.version());
                        reloads++;
                    }else t.readSync(new Reads(body),t.version());
                    if(body.available()!=0)throw new AssertionError("unread projector body");
                    snapshots++;
                }
            }
            if(tick==720)index(towers,targets);
            if(in.readLong()!=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong())same("random",1,0);
            ticks++;
        }
        cases++;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"regen.bin"))))){
            for(int i=0;i<12;i++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing regen data");
        }
        if(CheckForce.errors!=0)throw new AssertionError("regen mismatches "+CheckForce.errors);
        System.out.printf("OK regen build=%s cases=%d ticks=%d repairs=%d active=%d healing=%d boosted=%d partial=%d snapshots=%d reloads=%d scans=%d%n",
            Version.buildString(),cases,ticks,repairs,active,healing,boosted,partial,snapshots,reloads,scans);
    }
}
