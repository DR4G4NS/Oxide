import arc.Core;
import arc.struct.IntFloatMap;
import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.net.Net;
import mindustry.net.Packet;

/** Exercise real LExecutor cooldowns and payload calls with a fresh binding
 * on each operation. No entity or building transitions are mocked. */
public final class CheckLogicFreight {
    static final class History extends Net {
        final List<byte[]> sent=new ArrayList<>();
        History(){super(null);}
        public boolean active(){return true;}
        public boolean client(){return false;}
        public boolean server(){return true;}
        public void send(Object message,boolean reliable){
            if(!(message instanceof Packet p) || !reliable)throw new AssertionError(message);
            var bytes=new ByteArrayOutputStream();
            bytes.write(Net.getPacketId(p));
            p.write(new Writes(new DataOutputStream(bytes)));
            sent.add(bytes.toByteArray());
        }
    }
    static final Map<String,Integer> errors = new TreeMap<>();
    static void compare(String key,String context,Object rust,Object jar){
        if(!Objects.equals(rust,jar) && errors.merge(key,1,Integer::sum)<=4)
            System.err.println(context+" "+key+" Rust="+rust+" JAR="+jar);
    }

    static void check(Path dir) throws Exception {
        var history=new History();
        var original=Vars.net;
        var field=LExecutor.class.getDeclaredField("unitTimeouts");
        field.setAccessible(true);
        var times=(IntFloatMap)field.get(null);
        int attempts=0,calls=0,taken=0,dropped=0;
        var zero=CheckLogicControl.num(0);
        var take=new LExecutor.UnitControlI(LUnitControl.payTake,CheckLogicControl.num(1),zero,zero,zero,zero);
        var drop=new LExecutor.UnitControlI(LUnitControl.payDrop,zero,zero,zero,zero,zero);
        Vars.state.rules.logicUnitControl=true;
        Vars.collisions=new mindustry.entities.EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Vars.world.tiles.set(20,20,new mindustry.world.Tile(20,20,33,0,0));
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("logic-freight.bin"))))){
            while(in.available()>0){
                Groups.clear();
                Groups.unit.tree().clear();
                var a=Vars.content.unit(in.readShort()).create(Team.sharded);
                var target=Vars.content.unit(in.readShort());
                int scenario=in.readUnsignedByte();
                var b=target.create(scenario==4?Team.crux:Team.sharded);
                a.id=in.readInt();
                b.id=in.readInt();
                a.set(160f,160f);
                a.rotation=72f;
                b.set(in.readFloat(),in.readFloat());
                if(scenario==5)b.elevation=1;
                if(scenario==6)b.spawnedByCore=true;
                if(scenario==7)b.elevation=0;
                a.add();
                b.add();
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                for(int t=0;t<5;t++){
                    Time.time=in.readFloat();
                    int op=in.readUnsignedByte();
                    var exec=CheckLogicControl.executor(a);
                    exec.privileged=true;
                    history.sent.clear();
                    Vars.net=history;
                    (op==0?take:drop).run(exec);
                    Vars.net=original;
                    String context=a.type+" "+target+" case="+scenario+" step="+t;
                    compare("live",context,in.readInt(),Groups.unit.size());
                    int held=a instanceof Payloadc pay ? pay.payloads().size : 0;
                    compare("held",context,in.readInt(),held);
                    compare("clock",context,in.readFloat(),times.get(a.id));
                    int count=in.readUnsignedByte();
                    compare("calls",context,count,history.sent.size());
                    for(int i=0;i<count;i++){
                        var bytes=in.readNBytes(in.readUnsignedByte());
                        if(i<history.sent.size())compare("wire",context,Arrays.toString(bytes),Arrays.toString(history.sent.get(i)));
                    }
                    calls+=history.sent.size();
                    if(op==0)taken+=history.sent.size();
                    else dropped+=history.sent.size();
                    attempts++;
                }
            }
        }finally{Vars.net=original;}
        System.out.println("Logic freight instructions="+attempts+" calls="+calls+" takes="+taken+" drops="+dropped);
        if(attempts!=9000 || calls!=788 || taken!=394 || dropped!=394)
            throw new AssertionError("incomplete freight matrix");
        if(!errors.isEmpty())throw new AssertionError(errors);
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Vars.state.rules.unitCap=1000;
        Groups.resize(-250,-250,820,820);
        check(Path.of(args[0]));
    }
}
