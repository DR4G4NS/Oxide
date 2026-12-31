import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.logic.LAccess;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.world.Tile;
import mindustry.content.Blocks;
import mindustry.world.blocks.production.HeatCrafter;
import mindustry.world.blocks.heat.HeatProducer;
import mindustry.world.blocks.heat.HeatProducer.HeatProducerBuild;
import mindustry.world.blocks.production.GenericCrafter;
import mindustry.world.blocks.production.GenericCrafter.GenericCrafterBuild;
import mindustry.world.meta.Attribute;

/** Whole-state comparison before applying individual block snapshots and resuming a save. */
public final class CheckCrafters {
    static int cases,ticks,snapshots,reloads,errors;
    static String label;
    static boolean failed;

    static void difference(String message){
        if(!failed && ++errors<=24)System.err.println(label+" "+message);
        failed=true;
    }
    static GenericCrafterBuild place(GenericCrafter block){
        var tile=Vars.world.tile(16,16);
        tile.setAir();
        tile.setBlock(block,Team.sharded,0);
        tile.build.updateProximity();
        return (GenericCrafterBuild)tile.build;
    }

    static void test(DataInputStream in)throws Exception{
        var block=(GenericCrafter)Vars.content.block(in.readShort());
        Vars.world.tile(16,16).setAir();
        for(int i=0;i<block.size*block.size;i++){
            int p=in.readInt(),x=p>>16,y=p&65535;
            Vars.world.tiles.set(x,y,new Tile(x,y,in.readShort(),0,0));
        }
        HeatProducerBuild heater=null;
        if(block instanceof HeatCrafter){
            var source=Vars.world.tile(14,16);
            source.setBlock(Blocks.heatSource,Team.sharded,0);
            heater=(HeatProducerBuild)source.build;
        }
        var b=place(block);
        var production = new TraceProduction();
        failed=false;
        for(int t=1;t<=720;t++){
            label=block+" case="+cases+" tick="+t;
            Time.delta=in.readFloat();
            TraceTargets.advance(t);
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            float power=in.readFloat(),ambient=in.readFloat();
            Team.sharded.rules().cheat=in.readBoolean();
            b.enabled=in.readBoolean();
            if(in.readBoolean())b.applyBoost(1.75f,4f);
            if(in.readBoolean()){
                if(block.outputItems!=null)for(var stack:block.outputItems)b.items.remove(stack.item,b.items.get(stack.item));
                if(block.outputLiquids!=null)for(var stack:block.outputLiquids)b.liquids.remove(stack.liquid,b.liquids.get(stack.liquid));
            }
            for(var a:new Attribute[]{Attribute.heat,Attribute.spores,Attribute.steam})Vars.state.envAttrs.set(a,ambient);
            if(b.power!=null)b.power.status=power;
            int n=in.readUnsignedByte();
            for(int i=0;i<n;i++){
                var item=Vars.content.item(in.readShort());
                int offer=in.readInt(),count=0;
                for(int j=0;j<offer;j++)if(b.acceptItem(b,item)){
                    b.handleItem(b,item);
                    count++;
                }
                if(count!=in.readInt())difference("item "+item+" admission");
            }
            n=in.readUnsignedByte();
            for(int i=0;i<n;i++){
                var liquid=Vars.content.liquid(in.readShort());
                float offer=in.readFloat();
                float accepted=b.acceptLiquid(b,liquid)?Math.min(offer,block.liquidCapacity-b.liquids.get(liquid)):0;
                float expected=in.readFloat();
                if(accepted!=expected)difference("accepted "+liquid+" Rust="+expected+" JAR="+accepted);
                if(accepted>0)b.handleLiquid(b,liquid,accepted);
            }
            float inputHeat=in.readFloat();
            if(heater!=null)heater.heat=inputHeat;
            b.update();
            TraceTargets.sample(in,b,label);
            for(var sensor:new LAccess[]{LAccess.efficiency,LAccess.totalLiquids,LAccess.progress}){
                float expected=in.readFloat(),actual=(float)b.sense(sensor);
                if(expected!=actual)difference("logic "+sensor+" Rust="+expected+" JAR="+actual);
            }
            if(block instanceof HeatProducer || block instanceof HeatCrafter){
                float expected=in.readFloat(),actual=(float)b.sense(LAccess.heat);
                if(expected!=actual)difference("heat Rust="+expected+" JAR="+actual);
            }
            var rust=in.readNBytes(in.readUnsignedShort());
            var out=new ByteArrayOutputStream();
            b.writeSync(new Writes(new DataOutputStream(out)));
            var jar=out.toByteArray();
            int offset=Arrays.mismatch(rust,jar);
            if(offset>=0)difference("byte "+offset+" Rust="+HexFormat.of().formatHex(rust)+" JAR="+HexFormat.of().formatHex(jar));
            if(t%120==0){
                var body=new DataInputStream(new ByteArrayInputStream(rust));
                if(t==480){
                    b=place(block);
                    b.readAll(new Reads(body),b.version());
                    reloads++;
                }else{
                    b.readSync(new Reads(body),b.version());
                }
                if(body.available()!=0)throw new AssertionError(label+" trailing data");
                snapshots++;
            }
            production.compare(in, label);
            ticks++;
        }
        if(heater!=null)Vars.world.tile(14,16).setAir();
        cases++;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"crafts.bin"))))){
            while(in.available()>0)test(in);
        }
        if(errors!=0)throw new AssertionError("craft mismatches in "+errors+" cases");
        TraceProduction.report();
        TraceTargets.report(54000,51312);
        System.out.printf("OK crafters build=%s cases=%d ticks=%d snapshots=%d reloads=%d%n",Version.buildString(),cases,ticks,snapshots,reloads);
    }
}
