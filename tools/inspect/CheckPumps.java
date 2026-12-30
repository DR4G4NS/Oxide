import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.logic.LAccess;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.world.Tile;
import mindustry.world.blocks.production.*;
import mindustry.world.blocks.production.Fracker.FrackerBuild;
import mindustry.world.blocks.production.Pump.PumpBuild;
import mindustry.world.meta.Attribute;

/** Run production and consumption on each build before comparing the complete module body. */
public final class CheckPumps {
    static int cases,ticks,snapshots,errors;
    static String label;
    static boolean failed;

    static void difference(String message){
        if(!failed && ++errors<=15)System.err.println(label+" "+message);
        failed=true;
    }
    static void same(String field,float rust,float jar){
        if(rust!=jar)difference(field+" Rust="+rust+" JAR="+jar);
    }

    static void test(DataInputStream in)throws Exception{
        var block=Vars.content.block(in.readShort());
        Vars.world.tile(16,16).setAir();
        for(int i=0;i<block.size*block.size;i++){
            int p=in.readInt();
            int x=p>>16, y=p&65535;
            Vars.world.tiles.set(x,y,new Tile(x,y,in.readShort(),0,0));
        }
        var tile=Vars.world.tile(16,16);
        tile.setBlock(block,Team.sharded,0);
        var pump=(PumpBuild)tile.build;
        pump.updateProximity();
        var result=block instanceof SolidPump s?s.result:pump.liquidDrop;
        var fuel=block instanceof Fracker?Liquids.water:block==Blocks.reinforcedPump?Liquids.hydrogen:null;
        var production = new TraceProduction();
        failed=false;
        arc.math.Mathf.rand.setSeed(in.readLong());
        for(int tick=1;tick<=540;tick++){
            label=block+" case="+cases+" tick="+tick;
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            float power=in.readFloat(),ambient=in.readFloat(),offer=in.readFloat(),accepted=in.readFloat(),drain=in.readFloat();
            pump.enabled=in.readBoolean();
            if(in.readBoolean())pump.applyBoost(1.75f,4f);
            Team.sharded.rules().cheat=in.readBoolean();
            if(in.readBoolean()){
                if(!pump.acceptItem(pump,Items.sand))throw new AssertionError(label+" rejected sand");
                pump.handleItem(pump,Items.sand);
            }
            if(pump.power!=null)pump.power.status=power;
            Vars.state.envAttrs.set(Attribute.water,ambient);
            Vars.state.envAttrs.set(Attribute.oil,ambient);
            if(result!=null && drain>0)pump.liquids.remove(result,drain);
            if(offer>0){
                float amount=pump.acceptLiquid(pump,fuel)?Math.min(offer,block.liquidCapacity-pump.liquids.get(fuel)):0;
                same("admission",accepted,amount);
                if(amount>0)pump.handleLiquid(pump,fuel,amount);
            }
            pump.update();
            long a0=in.readLong(),a1=in.readLong();
            if(a0!=arc.math.Mathf.rand.getState(0) || a1!=arc.math.Mathf.rand.getState(1))
                difference("random stream after update");
            same("efficiency",in.readFloat(),pump.efficiency);
            same("warmup",in.readFloat(),pump instanceof SolidPump.SolidPumpBuild s?s.warmup:pump.warmup);
            same("clock",in.readFloat(),pump instanceof FrackerBuild f?f.accumulator:0);
            same("production",in.readFloat(),result==null?0:pump.liquids.get(result));
            same("fuel",in.readFloat(),fuel==null?0:pump.liquids.get(fuel));
            same("sand",in.readInt(),pump.items==null?0:pump.items.get(Items.sand));
            same("logic efficiency",in.readFloat(),(float)pump.sense(LAccess.efficiency));
            same("logic liquids",in.readFloat(),(float)pump.sense(LAccess.totalLiquids));
            var rust=in.readNBytes(in.readUnsignedShort());
            var out=new ByteArrayOutputStream();
            pump.writeSync(new Writes(new DataOutputStream(out)));
            var jar=out.toByteArray();
            int offset=Arrays.mismatch(rust,jar);
            if(offset>=0)difference("byte "+offset+" Rust="+HexFormat.of().formatHex(rust)+" JAR="+HexFormat.of().formatHex(jar));
            if(tick%90==0){
                var body=new DataInputStream(new ByteArrayInputStream(rust));
                pump.readSync(new Reads(body),pump.version());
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
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"pumps.bin"))))){
            while(in.available()>0)test(in);
        }
        if(errors!=0)throw new AssertionError("pump mismatches in "+errors+" cases");
        TraceProduction.report();
        System.out.printf("OK pumps build=%s cases=%d ticks=%d snapshots=%d%n",Version.buildString(),cases,ticks,snapshots);
    }
}
