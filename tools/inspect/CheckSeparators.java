import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.logic.LAccess;
import mindustry.world.blocks.production.Separator;
import mindustry.world.blocks.production.Separator.SeparatorBuild;

public final class CheckSeparators {
    static int cases,ticks,snapshots,reloads,errors,drops;
    static String label;
    static boolean failed;
    static void difference(String message) {
        if(!failed && ++errors<=16)System.err.println(label+" "+message);
        failed=true;
    }
    static SeparatorBuild place(Separator block,int pos){
        var tile=Vars.world.tile(pos);
        tile.setAir();
        tile.setBlock(block,Team.sharded,0);
        tile.build.updateProximity();
        return (SeparatorBuild)tile.build;
    }
    static void test(DataInputStream in)throws Exception{
        boolean campaign=in.readBoolean();
        var sector=Planets.serpulo.sectors.get(170);
        sector.info=new mindustry.game.SectorInfo();
        Vars.state.rules.sector=campaign?sector:null;
        var deltas=mindustry.game.SectorInfo.class.getDeclaredField("productionDeltas");
        deltas.setAccessible(true);
        var block=(Separator)Vars.content.block(in.readShort());
        int pos=in.readInt();
        var b=place(block,pos);
        int seed=in.readInt();
        if(seed!=b.seed)throw new AssertionError("initial seed "+block+" at "+pos+" Rust="+seed+" JAR="+b.seed);
        if(in.readBoolean())b.seed=Integer.MAX_VALUE-1;
        var production = new TraceProduction();
        failed=false;
        for(int t=1;t<=1080;t++){
            label=block+" case="+cases+" tick="+t;
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            b.power.status=in.readFloat();
            b.enabled=in.readBoolean();
            if(in.readBoolean())b.applyBoost(1.5f,3f);
            Team.sharded.rules().cheat=in.readBoolean();
            boolean supply=in.readBoolean();
            int drain=in.readInt();
            float offer=in.readFloat();
            if(drain>0)for(int i=0;i<8;i++)b.items.remove(Vars.content.item(i),drain);
            if(supply){
                int accepted=0;
                for(int j=0;j<14;j++)if(b.acceptItem(b,Items.scrap)){
                    b.handleItem(b,Items.scrap);
                    accepted++;
                }
                if(accepted!=in.readInt())difference("scrap admission");
            }
            float fuel=b.acceptLiquid(b,Liquids.slag)?Math.min(offer,block.liquidCapacity-b.liquids.get(Liquids.slag)):0;
            if(fuel!=in.readFloat())difference("slag supplied="+fuel);
            if(fuel>0)b.handleLiquid(b,Liquids.slag,fuel);
            int before=b.seed;
            b.update();
            if(before!=b.seed)drops++;
            if(campaign){
                int[] made=(int[])deltas.get(sector.info);
                for(int i=0;i<22;i++){
                    int actual=made==null?0:made[i],rust=in.readInt();
                    if(actual!=rust)difference("item "+i+" production Rust="+rust+" JAR="+actual);
                }
            }
            for(var sensor:new LAccess[]{LAccess.efficiency,LAccess.totalLiquids,LAccess.progress}){
                float expected=in.readFloat(),actual=(float)b.sense(sensor);
                if(expected!=actual)difference("logic "+sensor+" Rust="+expected+" JAR="+actual);
            }
            var rust=in.readNBytes(in.readUnsignedShort());
            var out=new ByteArrayOutputStream();
            b.writeSync(new Writes(new DataOutputStream(out)));
            var jar=out.toByteArray();
            int offset=Arrays.mismatch(rust,jar);
            if(offset>=0)difference("byte "+offset+" Rust="+HexFormat.of().formatHex(rust)+" JAR="+HexFormat.of().formatHex(jar));
            if(t%120==0){
                var body=new DataInputStream(new ByteArrayInputStream(rust));
                if(t%480==0){
                    b=place(block,pos);
                    b.readAll(new Reads(body),b.version());
                    reloads++;
                }else b.readSync(new Reads(body),b.version());
                if(body.available()!=0)throw new AssertionError(label+" trailing data");
                snapshots++;
            }
            production.compare(in, label);
            ticks++;
        }
        Vars.world.tile(pos).setAir();
        cases++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"separators.bin"))))){
            while(in.available()>0)test(in);
        }
        if(errors!=0)throw new AssertionError("separator mismatches in "+errors+" cases");
        TraceProduction.report();
        System.out.printf("OK separation build=%s cases=%d ticks=%d snapshots=%d reloads=%d drops=%d%n",Version.buildString(),cases,ticks,snapshots,reloads,drops);
    }
}
