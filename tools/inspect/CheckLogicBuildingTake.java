import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.blocks.payloads.*;
import mindustry.world.blocks.payloads.PayloadDeconstructor.PayloadDeconstructorBuild;

/** Compare the pickup call, the whole carrier stack and the building left
 * on the map. A work piece may travel with a deconstructor. */
public final class CheckLogicBuildingTake {
    static int tag(Payload p) {
        if(p==null)return 0;
        if(p instanceof UnitPayload u)return 2000+u.unit.type.id;
        return 1000+((BuildPayload)p).block().id;
    }
    static int content(Building b) {
        if(b instanceof PayloadDeconstructorBuild d && d.deconstructing!=null)
            return tag(d.deconstructing);
        return tag(b.getPayload());
    }
    static void check(Path dir) throws Exception {
        int cases=0,lifted=0,inner=0,errors=0,decoded=0,active=0;
        Vars.emptyTile=Vars.world.tile(0,0);
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-250,-250,820,820);
        var history=new CheckLogicFreight.History();
        var original=Vars.net;
        var zero=CheckLogicControl.num(0);
        var instruction=new LExecutor.UnitControlI(LUnitControl.payTake,zero,zero,zero,zero,zero);
        var tile=Vars.world.tile(14,14);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("logic-building-take.bin"))))){
            while(in.available()>0){
                var block=Vars.content.block(in.readShort());
                int mode=in.readUnsignedByte();
                var a=Vars.content.unit(in.readShort()).create(Team.sharded);
                a.id=in.readInt();
                tile.setBlock(block,Team.sharded,0);
                var b=tile.build;
                CheckCargoSensors.load(b,mode);
                a.set(112f,112f);
                a.add();
                var exec=CheckLogicControl.executor(a);
                exec.privileged=true;
                history.sent.clear();
                Time.time=300;
                Vars.net=history;
                instruction.run(exec);
                Vars.net=original;
                var stack=((Payloadc)a).payloads();
                Payload held=stack.isEmpty()?null:stack.peek();
                int nested=held instanceof BuildPayload build ? content(build.build) : 0;
                int field=tile.build==null ? -1 : content(tile.build);
                if(field==-1)lifted++;
                else if(held!=null)inner++;
                int n=in.readUnsignedByte();
                boolean equal=history.sent.size()==n;
                for(int i=0;i<n;i++){
                    var body=in.readNBytes(in.readUnsignedByte());
                    if(i>=history.sent.size() || !Arrays.equals(body,history.sent.get(i)))equal=false;
                }
                int expected=in.readShort(), next=in.readShort(), left=in.readShort();
                int length=in.readInt();
                if(length!=0){
                    var raw=new DataInputStream(new ByteArrayInputStream(in.readNBytes(length)));
                    Payload copy=Payload.read(arc.util.io.Reads.get(raw));
                    if(tag(copy)!=tag(held) || raw.available()!=0)equal=false;
                    if(copy instanceof BuildPayload c){
                        if(content(c.build)!=nested)equal=false;
                        if(mode>=3 && c.build instanceof PayloadDeconstructorBuild d){
                            var source=(PayloadDeconstructorBuild)b;
                            if(d.progress!=source.progress || !Arrays.equals(d.accum,source.accum)
                                    || d.getPayload()!=null || d.deconstructing==null)equal=false;
                            active++;
                        }
                    }
                    decoded++;
                }
                if(!equal || stack.size>1 || tag(held)!=expected || nested!=next || field!=left){
                    if(errors++<12)System.err.println(block+" "+a.type+" mode="+mode+" calls="+equal+
                        " Rust="+expected+"/"+next+"/"+left+" JAR="+tag(held)+"/"+nested+"/"+field);
                }
                stack.clear();
                a.remove();
                b.takePayload();
                tile.setAir();
                cases++;
            }
        }finally{Vars.net=original;}
        System.out.println("Logic building pickups cases="+cases+" lifted="+lifted+" contents="+inner+" decoded="+decoded+" active="+active);
        if(errors!=0 || cases!=688 || lifted!=110 || inner!=304 || decoded!=414 || active!=12)
            throw new AssertionError("pickup differences="+errors);
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckLogicControl.init();
        check(Path.of(args[0]));
    }
}
