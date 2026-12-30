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
import mindustry.type.Item;
import mindustry.world.*;
import mindustry.world.blocks.production.BeamDrill.BeamDrillBuild;
import mindustry.world.blocks.production.Drill.DrillBuild;
import mindustry.world.blocks.production.WallCrafter.WallCrafterBuild;

/** Feed resources to initialized buildings and let native proximity,
 * consumption, offload, sync and save readers drive the reference state. */
public final class CheckDrills {
    static int errors,cases,ticks,snapshots,reloads,delivered;
    static String label;
    static boolean failed;
    static void difference(String message){
        if(!failed&&++errors<=64)System.err.println(label+" "+message);
        failed=true;
    }
    static void same(String field,float rust,float jar){
        if(Float.floatToIntBits(rust)!=Float.floatToIntBits(jar))difference(field+" Rust="+rust+" JAR="+jar);
    }
    static Building place(Block block,int rotation){
        var tile=Vars.world.tile(16,16);
        tile.setAir();
        tile.setBlock(block,Team.sharded,rotation);
        tile.build.updateProximity();
        return tile.build;
    }
    static void test(DataInputStream in)throws Exception{
        Groups.clear();
        Vars.world.resize(32,32).fill();
        Time.time=0;
        Time.setInternalTime(0);
        var block=Vars.content.block(in.readShort());
        int rotation=in.readUnsignedByte();
        for(int i=in.readUnsignedShort();i>0;i--){
            int p=in.readInt(),x=p>>16,y=p&65535;
            Vars.world.tiles.set(x,y,new Tile(x,y,in.readShort(),in.readShort(),in.readShort()));
        }
        int output=in.readInt();
        if(output>=0)Vars.world.tile(output).setBlock(Vars.content.block(345),Team.sharded,0);
        var b=place(block,rotation);
        var production = new TraceProduction();
        failed=false;
        arc.math.Mathf.rand.setSeed(in.readLong());
        for(int t=1;t<=960;t++){
            label=block+" case="+cases+" tick="+t;
            Time.delta=in.readFloat();
            TraceTargets.advance(t);
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            Vars.state.updateId++;
            float status=in.readFloat();
            if(b.power!=null)b.power.status=status;
            b.enabled=in.readBoolean();
            if(in.readBoolean())b.applyBoost(1.75f,4f);
            Team.sharded.rules().cheat=in.readBoolean();
            if(in.readBoolean()){
                var item=Vars.content.item(3);
                int accepted=0;
                for(int i=0;i<7;i++)if(b.acceptItem(b,item)){
                    b.handleItem(b,item);
                    accepted++;
                }
                same("graphite",in.readInt(),accepted);
            }
            for(int id;(id=in.readShort())!=-1;){
                var liquid=Vars.content.liquid(id);
                float offer=in.readFloat();
                float accepted=b.acceptLiquid(b,liquid)?Math.min(offer,block.liquidCapacity-b.liquids.get(liquid)):0f;
                same(liquid+" admission",in.readFloat(),accepted);
                if(accepted>0)b.handleLiquid(b,liquid,accepted);
            }
            b.update();
            long a0=in.readLong(),a1=in.readLong();
            if(a0!=arc.math.Mathf.rand.getState(0) || a1!=arc.math.Mathf.rand.getState(1))
                difference("random stream after update");
            if(output>=0){
                int total=Vars.world.tile(output).build.items.total();
                same("sink",in.readInt(),total);
                if(t==960)delivered+=total;
            }
            if(b instanceof DrillBuild drill){
                same("progress",in.readFloat(),drill.progress);
                same("warmup",in.readFloat(),drill.warmup);
            }else if(b instanceof BeamDrillBuild drill){
                same("time",in.readFloat(),drill.time);
                same("warmup",in.readFloat(),drill.warmup);
            }else if(b instanceof WallCrafterBuild drill){
                same("time",in.readFloat(),drill.time);
                same("warmup",in.readFloat(),drill.warmup);
            }else throw new AssertionError(block);
            TraceTargets.sample(in,b,label);
            same("efficiency",in.readFloat(),(float)b.sense(LAccess.efficiency));
            same("liquids",in.readFloat(),(float)b.sense(LAccess.totalLiquids));
            same("firstItem",in.readShort(),b.senseObject(LAccess.firstItem) instanceof Item item?item.id:-1);
            same("sensed progress",in.readFloat(),(float)b.sense(LAccess.progress));
            same("items",in.readFloat(),(float)b.sense(LAccess.totalItems));
            var rust=in.readNBytes(in.readUnsignedShort());
            var out=new ByteArrayOutputStream();
            b.writeSync(new Writes(new DataOutputStream(out)));
            var jar=out.toByteArray();
            int offset=Arrays.mismatch(rust,jar);
            if(offset>=0)difference("byte "+offset+" Rust="+HexFormat.of().formatHex(rust)+" JAR="+HexFormat.of().formatHex(jar));
            if(t%120==0){
                var body=new DataInputStream(new ByteArrayInputStream(rust));
                if(t==480){
                    b=place(block,rotation);
                    b.readAll(new Reads(body),b.version());
                    reloads++;
                }else b.readSync(new Reads(body),b.version());
                if(body.available()!=0)throw new AssertionError(label+" trailing data");
                snapshots++;
            }
            production.compare(in, label);
            ticks++;
        }
        cases++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"drills.bin"))))){
            while(in.available()>0)test(in);
        }
        if(errors!=0)throw new AssertionError("drill mismatches in "+errors+" cases");
        TraceProduction.report();
        TraceTargets.report(76800,75506);
        System.out.printf("OK drills build=%s cases=%d ticks=%d snapshots=%d reloads=%d delivered=%d%n",Version.buildString(),cases,ticks,snapshots,reloads,delivered);
    }
}
