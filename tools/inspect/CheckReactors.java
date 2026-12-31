import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.logic.LAccess;
import mindustry.content.Blocks;
import mindustry.entities.Puddles;
import mindustry.world.Tile;
import arc.math.Mathf;
import mindustry.world.blocks.heat.HeatProducer.HeatProducerBuild;
import mindustry.world.blocks.power.NuclearReactor;
import mindustry.world.blocks.power.ImpactReactor;
import mindustry.world.blocks.power.VariableReactor;
import mindustry.world.blocks.power.HeaterGenerator;
import mindustry.world.blocks.power.PowerGenerator;
import mindustry.world.blocks.power.PowerGenerator.GeneratorBuild;

/** Drive the native consumer modules before checking production and the full wire body. */
public final class CheckReactors {
    static int cases,ticks,snapshots,reloads,errors;
    static String label;
    static boolean failed, killed, explosive;
    static int failures;

    // Record the native failure decision without running game-over, graphical
    // effects or the network handlers of a full game session.
    static void observe(PowerGenerator block){
        if(block instanceof VariableReactor flux){
            block.buildType=()->flux.new VariableReactorBuild(){
                @Override public void kill(){killed=true;explosive=shouldExplode();}
            };
        }else if(block instanceof HeaterGenerator neo){
            block.buildType=()->neo.new HeaterGeneratorBuild(){
                @Override public void kill(){killed=true;explosive=shouldExplode();}
            };
        }else if(block instanceof NuclearReactor nuclear){
            block.buildType=()->nuclear.new NuclearReactorBuild(){
                @Override public void kill(){killed=true;explosive=shouldExplode();}
            };
        }else if(block instanceof ImpactReactor impact){
            block.buildType=()->impact.new ImpactReactorBuild(){
                @Override public void kill(){killed=true;explosive=shouldExplode();}
            };
        }else throw new AssertionError(block);
    }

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
        Time.time=0;
        Time.setInternalTime(0);
        observe(block);
        var source=Vars.world.tile(13,16);
        source.setAir();
        if(block instanceof VariableReactor)source.setBlock(Blocks.heatSource,Team.sharded,0);
        killed=false;
        var b=place(block);
        failed=false;
        Mathf.rand.setSeed(in.readLong());
        for(int t=1;t<=960;t++){
            label=block+" case="+cases+" tick="+t;
            Time.delta=in.readFloat();
            TraceTargets.advance(t);
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            b.enabled=in.readBoolean();
            Team.sharded.rules().cheat=in.readBoolean();
            if(in.readBoolean()){
                var output=Vars.content.liquid(4);
                b.liquids.remove(output,b.liquids.get(output));
            }
            var heat=in.readFloat();
            if(source.build instanceof HeatProducerBuild heater)heater.heat=heat;
            b.power.status=in.readFloat();
            if(in.readBoolean())b.applyBoost(1.75f,4f);
            boolean shot=in.readBoolean();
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
            Vars.state.updateId++;
            b.update();
            if(shot)b.kill();
            boolean death=in.readBoolean();
            if(death!=killed)difference("failure Rust="+death+" JAR="+killed);
            if(death){
                if(in.readBoolean()!=explosive)difference("blast threshold");
                if(in.readBoolean()){
                    for(int x=8;x<=24;x++)for(int y=8;y<=24;y++){
                        var tile=Vars.world.tile(x,y);
                        Vars.world.tiles.setPuddle(tile.array(),null);
                    }
                    Time.clear();
                    mindustry.gen.Groups.bullet.clear();
                    Mathf.rand.setSeed(1111);
                    b.onExplosion();
                    // The failure hook intercepted kill(). Remove the old reactor
                    // before its delayed area damage can hit the same building again.
                    Vars.world.tile(16,16).setAir();
                    for(int x=8;x<=24;x++)for(int y=8;y<=24;y++){
                        var p=Puddles.get(Vars.world.tile(x,y));
                        int liquid=in.readShort();
                        same("puddle "+x+","+y,liquid,p==null?-1:p.liquid.id);
                        if(liquid!=-1){
                            same("amount",in.readFloat(),p==null?0:p.amount);
                            same("accepting",in.readFloat(),p==null?0:p.accepting);
                        }
                    }
                    if(Mathf.rand.nextLong()!=in.readLong())difference("blast RNG");
                    if(block instanceof NuclearReactor){
                        same("fireballs",in.readInt(),mindustry.gen.Groups.bullet.size());
                        Time.delta=1f;
                        for(int i=0;i<48;i++){
                            Time.update();
                            int count=0;
                            for(var tile:Vars.world.tiles)if(mindustry.entities.Fires.get(tile)!=null)count++;
                            int expected=in.readInt();
                            same("fires tick "+i,expected,count);
                            for(int j=0;j<expected;j++){
                                int p=in.readInt();
                                if(mindustry.entities.Fires.get(Vars.world.tile(p))==null)difference("ignition "+p);
                            }
                        }
                    }
                }
                ticks++;
                failures++;
                break;
            }
            long a0=in.readLong(),a1=in.readLong();
            if(a0!=Mathf.rand.getState(0) || a1!=Mathf.rand.getState(1))
                difference("stream before next reactor update");
            same("power",in.readFloat(),b.getPowerProduction());
            same("warmup",in.readFloat(),b.warmup());
            if(b instanceof NuclearReactor.NuclearReactorBuild n)same("delivered heat",in.readFloat(),n.heat());
            TraceTargets.sample(in,b,label);
            same("efficiency",in.readFloat(),(float)b.sense(LAccess.efficiency));
            same("liquids",in.readFloat(),(float)b.sense(LAccess.totalLiquids));
            same("heat",in.readFloat(),(float)b.sense(LAccess.heat));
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
            ticks++;
        }
        Vars.world.tile(16,16).setAir();
        source.setAir();
        cases++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        for(int x=0;x<32;x++)for(int y=0;y<32;y++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"reactors.bin"))))){
            while(in.available()>0)test(in);
        }
        if(errors!=0)throw new AssertionError("reactor mismatches in "+errors+" cases");
        TraceTargets.report(24858,20425);
        System.out.printf("OK reactors build=%s cases=%d ticks=%d snapshots=%d reloads=%d failures=%d%n",Version.buildString(),cases,ticks,snapshots,reloads,failures);
    }
}
