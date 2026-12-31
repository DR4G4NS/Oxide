import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.logic.LAccess;
import mindustry.world.Tile;
import mindustry.world.meta.Attribute;
import mindustry.world.blocks.power.PowerGenerator;
import mindustry.world.blocks.power.PowerGenerator.GeneratorBuild;

/** Drive the native consumer modules before checking production and the full wire body. */
public final class CheckGenerators {
    static int cases,ticks,snapshots,reloads,errors;
    static String label;
    static boolean failed;
    static void difference(String message){
        if(!failed && ++errors<=48)System.err.println(label+" "+message);
        failed=true;
    }
    static void same(String field,float rust,float jar){
        if(rust!=jar)difference(field+" Rust="+rust+" JAR="+jar);
    }
    static GeneratorBuild place(PowerGenerator block){
        var tile=Vars.world.tile(16,16);
        tile.setAir();
        tile.setBlock(block,Team.sharded,0);
        tile.build.updateProximity();
        return (GeneratorBuild)tile.build;
    }
    static void test(DataInputStream in)throws Exception{
        var block=(PowerGenerator)Vars.content.block(in.readShort());
        Vars.world.tile(16,16).setAir();
        for(int j=0;j<block.size*block.size;j++){
            int p=in.readInt(),x=p>>16,y=p&65535;
            Vars.world.tiles.set(x,y,new Tile(x,y,in.readShort(),0,0));
        }
        var b=place(block);
        var production = new TraceProduction();
        failed=false;
        arc.math.Mathf.rand.setSeed(in.readLong());
        for(int t=1;t<=960;t++){
            label=block+" case="+cases+" tick="+t;
            Time.delta=in.readFloat();
            TraceTargets.advance(t);
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            b.enabled=in.readBoolean();
            if(in.readBoolean())b.applyBoost(1.75f,4f);
            Team.sharded.rules().cheat=in.readBoolean();
            Vars.state.rules.lighting=in.readBoolean();
            float ambient=in.readFloat();
            for(var attr:new Attribute[]{Attribute.light,Attribute.steam,Attribute.heat})Vars.state.envAttrs.set(attr,ambient);
            Vars.state.rules.ambientLight.a=in.readFloat();
            Vars.state.rules.solarMultiplier=in.readFloat();
            int item=in.readShort();
            if(item>=0){
                var input=Vars.content.item(item);
                int accepted=0,amount=in.readInt();
                for(int i=0;i<amount;i++)if(b.acceptItem(b,input)){
                    b.handleItem(b,input);
                    accepted++;
                }
                same(input+" admission",in.readInt(),accepted);
            }
            float offer=in.readFloat();
            if(offer>0)for(int id;(id=in.readShort())!=-1;){
                var liquid=Vars.content.liquid(id);
                float accepted=b.acceptLiquid(b,liquid)?Math.min(offer,block.liquidCapacity-b.liquids.get(liquid)):0;
                same(liquid+" admission",in.readFloat(),accepted);
                if(accepted>0)b.handleLiquid(b,liquid,accepted);
            }
            b.update();
            long a0=in.readLong(),a1=in.readLong();
            if(a0!=arc.math.Mathf.rand.getState(0) || a1!=arc.math.Mathf.rand.getState(1))
                difference("random stream after update");
            same("power",in.readFloat(),b.getPowerProduction());
            same("warmup",in.readFloat(),b.warmup());
            TraceTargets.sample(in,b,label);
            same("efficiency",in.readFloat(),(float)b.sense(LAccess.efficiency));
            same("liquids",in.readFloat(),(float)b.sense(LAccess.totalLiquids));
            var rust=in.readNBytes(in.readUnsignedShort());
            var out=new ByteArrayOutputStream();
            b.writeSync(new Writes(new DataOutputStream(out)));
            var jar=out.toByteArray();
            int offset=Arrays.mismatch(rust,jar);
            if(offset>=0)difference("byte "+offset+" Rust="+HexFormat.of().formatHex(rust)+" JAR="+HexFormat.of().formatHex(jar));
            if(t%120==0){
                var body=new DataInputStream(new ByteArrayInputStream(rust));
                if(t%480==0){
                    b=place(block);
                    b.readAll(new Reads(body),b.version());
                    reloads++;
                }else b.readSync(new Reads(body),b.version());
                if(body.available()!=0)throw new AssertionError(label+" trailing data");
                snapshots++;
            }
            production.compare(in, label);
            ticks++;
        }
        Vars.world.tile(16,16).setAir();
        cases++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"generators.bin"))))){
            while(in.available()>0)test(in);
        }
        if(errors!=0)throw new AssertionError("generator mismatches in "+errors+" cases");
        TraceProduction.report();
        TraceTargets.report(46080,37722);
        System.out.printf("OK generators build=%s cases=%d ticks=%d snapshots=%d reloads=%d%n",Version.buildString(),cases,ticks,snapshots,reloads);
    }
}
