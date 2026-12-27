import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.world.blocks.payloads.BuildPayload;
import mindustry.world.blocks.payloads.PayloadMassDriver.PayloadDriverBuild;

/** Competing payload senders, with a receiver drained between shots. */
public final class CheckPayloadDrivers{
    static int ticks,bodies,delivered;
    static void run(DataInputStream in,int mode)throws Exception{
        Vars.world.resize(32,32).fill();
        var block=Vars.content.block(in.readShort());
        var drivers=new PayloadDriverBuild[in.readUnsignedByte()];
        for(int i=0;i<drivers.length;i++){
            var tile=Vars.world.tile(in.readInt());
            tile.setBlock(block,Team.sharded,i);
            tile.build.updateProximity();
            drivers[i]=(PayloadDriverBuild)tile.build;
        }
        Time.clear();Time.time=240;Time.setInternalTime(240);
        for(int tick=1;tick<=1440;tick++){
            CheckDucts.clock(in);
            for(var t:drivers){
                t.link=in.readInt();
                t.power.status=in.readFloat();
                t.enabled=in.readBoolean();
                if(in.readBoolean())t.applyBoost(1.5f,2f);
                if(in.readBoolean()){
                    if(t.payload==null || t.loaded)throw new AssertionError("premature unloading");
                    t.payload=null;
                    delivered++;
                }
                if(in.readBoolean()){
                    var wall=new BuildPayload(Vars.content.block(216),Team.sharded);
                    if(!t.acceptPayload(t,wall))throw new AssertionError("cargo rejected");
                    t.handlePayload(t,wall);
                }
            }
            for(var t:drivers)t.update();
            for(var t:drivers){
                String key=" "+block+" scenario="+mode+" tick="+tick+" pos="+t.pos();
                CheckTerrain.equal("barrel"+key,in.readFloat(),t.payLength);
                CheckTerrain.equal("delay"+key,in.readFloat(),Math.max(t.effectDelayTimer,0f));
                int n=in.readUnsignedByte();
                if(n!=t.waitingShooters.size)throw new AssertionError("queue"+key+" Oxide="+n+" JAR="+t.waitingShooters.size);
                for(var b:t.waitingShooters)if(b.pos()!=in.readInt())throw new AssertionError("order"+key);
                CheckDucts.check(in,t,tick);
                bodies++;
            }
            ticks++;
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"payload-drivers.bin"))))){
            for(int mode=0;mode<6;mode++)run(in,mode);
            if(in.read()!=-1)throw new AssertionError("extra payload drive data");
        }
        System.out.println("OK payload drivers build="+Version.buildString()+" ticks="+ticks+" bodies="+bodies+" delivered="+delivered);
    }
}
