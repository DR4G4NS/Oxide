import arc.util.Time;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.world.blocks.distribution.ItemBridge.ItemBridgeBuild;

/** Compare both ends of an active link against vanilla before and after world reloads. */
public final class CheckBridges {
    static ItemBridgeBuild place(int block,int x,int y) {
        var tile=Vars.world.tile(x,y);
        tile.setAir();
        tile.setBlock(Vars.content.block(block),Team.sharded,0);
        tile.build.updateProximity();
        return (ItemBridgeBuild)tile.build;
    }

    static ItemBridgeBuild check(DataInputStream in,ItemBridgeBuild t,int tick) throws IOException {
        byte[] rust=in.readNBytes(in.readInt());
        var out=new ByteArrayOutputStream();
        t.writeSync(Writes.get(new DataOutputStream(out)));
        byte[] jar=out.toByteArray();
        int offset=Arrays.mismatch(rust,jar);
        if(offset>=0){
            var hex=HexFormat.of();
            throw new AssertionError(t.block+" at "+t.tileX()+", tick "+tick+", byte "+offset+" Oxide="+hex.formatHex(rust)+" JAR="+hex.formatHex(jar));
        }
        if(tick%360==0){
            t=place(t.block.id,t.tileX(),t.tileY());
            var source=new DataInputStream(new ByteArrayInputStream(rust));
            t.readAll(Reads.get(source),t.version());
            if(source.available()!=0)throw new AssertionError("trailing bridge body");
        }
        return t;
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"bridges.bin"))))){
            final int y=16;
            for(int block:new int[]{262,263,293,294,293,294}){
                int fluid=in.readShort();
                var production=fluid==0?null:new TraceProduction();
                var f=Vars.world.tile(15,y);
                f.setBlock(Vars.content.block(413),Team.sharded,0);
                var a=place(block,16,y);
                var b=place(block,block==262 || block==293 ? 20:28,y);
                for(int tick=1;tick<=960;tick++){
                    Time.time=in.readFloat();
                    Time.setInternalTime(Time.time);
                    float power=in.readFloat();
                    a.link=in.readInt();
                    b.link=in.readInt();
                    a.enabled=in.readBoolean();
                    b.enabled=in.readBoolean();
                    if(in.readBoolean())a.applyBoost(1.75f,2);
                    boolean drain=in.readBoolean();
                    if(a.power!=null){
                        a.power.status=power;
                        b.power.status=0.5f;
                    }
                    if(block<290){
                        var item=Vars.content.item(tick*7%22);
                        if(drain)b.items.remove(item,1);
                        boolean ok=a.acceptItem(f.build,item);
                        if(ok!=in.readBoolean())throw new AssertionError("admission "+block+" tick "+tick);
                        if(ok)a.handleItem(f.build,item);
                    }else{
                        var liquid=Vars.content.liquid(fluid);
                        if(drain)b.liquids.remove(liquid,3.5f);
                        float filled=a.acceptLiquid(f.build,liquid) ? Math.min(5.25f,a.block.liquidCapacity-a.liquids.get(liquid)):0;
                        CheckTerrain.equal("liquid "+block+" tick "+tick,in.readFloat(),filled);
                        if(filled>0)a.handleLiquid(f.build,liquid,filled);
                    }
                    a.update();
                    b.update();
                    a=check(in,a,tick);
                    b=check(in,b,tick);
                    if(production!=null)production.compare(in,"bridge="+block+" t="+tick);
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing fixture");
        }
        TraceProduction.report();
        System.out.println("OK bridges build="+Version.buildString()+" ticks=5760 bodies=11520 reloads=24");
    }
}
