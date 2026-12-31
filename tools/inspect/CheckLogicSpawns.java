import arc.Core;
import arc.Events;
import arc.math.Mathf;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.WaveSpawner;
import mindustry.content.StatusEffects;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.game.EventType.UnitSpawnEvent;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.net.*;

/** Trace actual world-processor calls on an active server. Only messages
 * produced during the instruction enter the capture. */
public final class CheckLogicSpawns {
    static final List<byte[]> sent=new ArrayList<>();
    static final Map<String,Integer> differences=new TreeMap<>();
    static int attempts,created,effects,events;
    static String context;
    static void equal(String label,Object expected,Object actual) {
        if(!Objects.equals(expected,actual) && differences.merge(label,1,Integer::sum)<=3)
            System.err.println(context+" "+label+" Rust="+expected+" JAR="+actual);
    }
    static void init(){
        Version.init();
        CheckLogicControl.init();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        Vars.spawner=new WaveSpawner();
        Groups.resize(-250,-250,756,756);
        Events.on(UnitSpawnEvent.class,e->events++);
        Vars.net=new Net(null){
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public void send(Object msg,boolean reliable){
                if(!(msg instanceof Packet p) || reliable) throw new AssertionError("unexpected packet "+msg);
                var bytes=new ByteArrayOutputStream();
                bytes.write(Net.getPacketId(p));
                p.write(new Writes(new DataOutputStream(bytes)));
                sent.add(bytes.toByteArray());
            }
        };
    }

    static void attempt(DataInputStream in)throws IOException{
        var type=Vars.content.unit(in.readShort());
        int mode=in.readInt(),seed=in.readInt();
        String source=in.readUTF();
        context=type+" mode="+mode;
        Groups.clear();
        Vars.state=new GameState();
        var rules=Vars.state.rules;
        rules.unitCapVariable=false;
        rules.unitCap=mode>=4 && mode<=7?0:10;
        rules.disableUnitCap=false;
        rules.pvp=mode==6;
        if(mode==8)rules.bannedUnits.add(type);
        rules.unitWhitelist=mode==9;
        var exec=new LExecutor();
        exec.privileged=mode!=11;
        exec.team=Team.sharded;
        exec.load(LAssembler.assemble(source,exec.privileged));
        if(exec.optionalVar("kind")!=null)exec.optionalVar("kind").setobj(type);
        sent.clear();
        int before=events;
        Mathf.rand.setSeed(seed);
        for(int i=0;i<exec.instructions.length;i++)exec.runOnce();
        float next=Mathf.rand.nextFloat();
        var result=exec.optionalVar("result");
        Unit u=result.obj() instanceof Unit unit ? unit:null;
        boolean createdHere=in.readBoolean();
        equal("spawn",createdHere,u!=null);
        equal("added",u!=null?1:0,Groups.unit.size());
        equal("event",u!=null?1:0,events-before);
        if(u==null)equal("preserved",91.,result.num());
        else{
            created++;
            equal("registered",true,Groups.unit.getByID(u.id)==u);
            equal("type",type,u.type);
        }
        if(createdHere){
            int team=in.readUnsignedByte(),kind=in.readUnsignedByte();
            var expected=new float[8];
            for(int i=0;i<expected.length;i++)expected[i]=in.readFloat();
            if(u!=null){
                equal("team",team,u.team.id);
                equal("class",kind,u.classId());
                var actual=new float[]{u.x,u.y,u.rotation,u.health,u.shield,u.elevation,
                    u.getDuration(StatusEffects.unmoving),u.getDuration(StatusEffects.invincible)};
                for(int i=0;i<expected.length;i++)equal("field"+i,expected[i],actual[i]);
            }
        }
        equal("next random",in.readFloat(),next);
        int n=in.readUnsignedByte();
        equal("calls",n,sent.size());
        for(int i=0;i<n;i++){
            var rust=in.readNBytes(in.readUnsignedShort());
            if(i<sent.size()&&!Arrays.equals(rust,sent.get(i)))
                equal("call bytes",Arrays.toString(rust),Arrays.toString(sent.get(i)));
        }
        effects+=sent.size();
        attempts++;
    }

    public static void main(String[] args)throws IOException{
        init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"spawns.bin"))))){
            for(int i=0;i<840;i++)attempt(in);
            if(in.read()!=-1)throw new AssertionError("trailing spawn sample");
        }
        if(!differences.isEmpty())throw new AssertionError("spawn differences "+differences);
        System.out.println("OK logic spawns build="+Version.buildString()+" types="+Vars.content.units().size+
            " attempts="+attempts+" created="+created+" events="+events+" calls="+effects);
    }
}
