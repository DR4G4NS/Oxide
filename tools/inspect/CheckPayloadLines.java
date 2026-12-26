import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.world.blocks.payloads.BuildPayload;
import mindustry.world.blocks.payloads.PayloadConveyor.PayloadConveyorBuild;
import mindustry.world.blocks.payloads.PayloadRouter.PayloadRouterBuild;

/** Same-time downstream updates and selection through straight and cyclic lines. */
public final class CheckPayloadLines{
    static int ticks,bodies,delivered;
    static void run(DataInputStream in,int mode)throws Exception{
        Vars.world.resize(32,32).fill();
        var line=new PayloadConveyorBuild[in.readUnsignedByte()];
        for(int i=0;i<line.length;i++){
            var tile=Vars.world.tile(in.readInt());
            tile.setBlock(Vars.content.block(in.readShort()),Team.sharded,in.readUnsignedByte());
            line[i]=(PayloadConveyorBuild)tile.build;
            if(tile.build instanceof PayloadRouterBuild b)b.sorted=Vars.content.block(216);
        }
        for(var t:line)t.updateProximity();
        Time.clear();Time.time=240;Time.setInternalTime(240);
        for(int tick=1;tick<=1440;tick++){
            CheckDucts.clock(in);
            for(var t:line){
                t.enabled=in.readBoolean();
                if(in.readBoolean()){
                    if(t.takePayload()==null)throw new AssertionError("removed empty slot");
                    delivered++;
                }
                int cargo=in.readShort();
                if(cargo!=-1){
                    var wall=new BuildPayload(Vars.content.block(cargo),Team.sharded);
                    if(!t.acceptPayload(t,wall))throw new AssertionError("rejected input");
                    t.handlePayload(t,wall);
                }
            }
            for(var t:line)t.update();
            for(var t:line){
                String key=" "+t.block+" scenario="+mode+" tick="+tick+" pos="+t.pos();
                int step=in.readInt(),accepted=in.readInt();
                if(step!=t.step||accepted!=t.stepAccepted)throw new AssertionError("step"+key+" Oxide="+step+"/"+accepted+" JAR="+t.step+"/"+t.stepAccepted);
                CheckTerrain.equal("animation"+key,in.readFloat(),t.animation);
                CheckTerrain.equal("previous"+key,in.readFloat(),t.lastInterp);
                CheckTerrain.equal("current"+key,in.readFloat(),t.curInterp);
                CheckDucts.check(in,t,tick);
                bodies++;
            }
            ticks++;
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"payload-lines.bin"))))){
            for(int mode=0;mode<8;mode++)run(in,mode);
            if(in.read()!=-1)throw new AssertionError("extra payload line data");
        }
        System.out.println("OK payload lines build="+Version.buildString()+" ticks="+ticks+" bodies="+bodies+" delivered="+delivered);
    }
}
