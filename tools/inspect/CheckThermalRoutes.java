import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.logic.LAccess;

/** Heat networks updated in placement order and in reverse, using initialized vanilla buildings. */
public final class CheckThermalRoutes {
    static int cases,ticks,snapshots,reloads,errors;
    static boolean mismatch;
    static String label;
    static void difference(String message){
        if(!mismatch)System.err.println(label+" "+message);
        if(!mismatch)errors++;
        mismatch=true;
    }
    record Site(int block,int pos,int rot){}
    static void clear(Site[] sites){
        for(var s:sites)Vars.world.tile(s.pos).setAir();
    }
    static Building[] place(Site[] sites){
        var buildings=new Building[sites.length];
        for(int i=0;i<sites.length;i++){
            var s=sites[i];
            var tile=Vars.world.tile(s.pos);
            tile.setBlock(Vars.content.block(s.block),Team.sharded,s.rot);
            buildings[i]=tile.build;
        }
        for(var b:buildings)b.updateProximity();
        return buildings;
    }
    static void test(DataInputStream in)throws Exception{
        var sites=new Site[in.readUnsignedByte()];
        for(int i=0;i<sites.length;i++)sites[i]=new Site(in.readShort(),in.readInt(),in.readUnsignedByte());
        var buildings=place(sites);
        mismatch=false;
        for(int t=1;t<=600;t++){
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            Vars.state.updateId++;
            for(var b:buildings){
                b.enabled=in.readBoolean();
                float power=in.readFloat();
                if(b.power!=null)b.power.status=power;
            }
            for(var b:buildings)b.update();
            byte[][] data=new byte[sites.length][];
            for(int i=0;i<sites.length;i++){
                var b=buildings[i];
                label="case="+cases+" tick="+t+" "+b.block+" at "+b.tileX()+","+b.tileY();
                float rust=in.readFloat(),jar=(float)b.sense(LAccess.heat);
                if(rust!=jar)difference("heat Rust="+rust+" JAR="+jar);
                data[i]=in.readNBytes(in.readUnsignedShort());
                var out=new ByteArrayOutputStream();
                b.writeSync(new Writes(new DataOutputStream(out)));
                byte[] actual=out.toByteArray();
                int offset=Arrays.mismatch(data[i],actual);
                if(offset>=0)difference("byte "+offset+" Rust="+HexFormat.of().formatHex(data[i])+" JAR="+HexFormat.of().formatHex(actual));
            }
            if(t%120==0){
                if(t==480){
                    clear(sites);
                    buildings=place(sites);
                }
                for(int i=0;i<sites.length;i++){
                    var b=buildings[i];
                    var body=new DataInputStream(new ByteArrayInputStream(data[i]));
                    if(t==480){
                        b.readAll(new Reads(body),b.version());
                        reloads++;
                    }else b.readSync(new Reads(body),b.version());
                    if(body.available()!=0)throw new AssertionError(label+" trailing data");
                    snapshots++;
                }
            }
            ticks++;
        }
        clear(sites);
        cases++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"heat.bin"))))){
            while(in.available()>0)test(in);
        }
        if(errors!=0)throw new AssertionError("thermal mismatches in "+errors+" cases");
        System.out.printf("OK thermal build=%s cases=%d ticks=%d snapshots=%d reloads=%d%n",Version.buildString(),cases,ticks,snapshots,reloads);
    }
}
