import arc.Core;
import arc.struct.IntFloatMap;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.core.Version;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.blocks.payloads.*;

/** Logic may hold a direct reference after a kill, even though binding
 * requires a valid unit. Native deserialization also clears transient death. */
final class CheckFallingFreight {
    final CheckLogicFreight.History history=new CheckLogicFreight.History();
    final Map<String,Integer> errors=new TreeMap<>();
    IntFloatMap times;
    int cases,calls,held,samples;
    String where;

    void compare(String key,Object value,Object actual){
        if(!Objects.equals(value,actual)&&errors.merge(key,1,Integer::sum)<=3)
            System.err.println(where+" "+key+" Oxide="+value+" JAR="+actual);
    }

    void act(DataInputStream in,Unit u,Building processor)throws Exception{
        String code=in.readUTF();
        if(code.isEmpty())return;
        var exec=new LExecutor();
        exec.team=processor.team;
        exec.privileged=code.startsWith("setprop");
        exec.load(LAssembler.assemble(code,exec.privileged));
        exec.thisv.setconst(processor);
        exec.optionalVar("plane").setobj(u);
        if(exec.instructions.length!=code.lines().count())throw new AssertionError(where+" code "+code);
        var original=Vars.net;
        history.sent.clear();
        try{
            Vars.net=history;
            for(int i=0;i<exec.instructions.length;i++)exec.runOnce();
        }finally{Vars.net=original;}
        int count=in.readUnsignedByte();
        compare("calls",count,history.sent.size());
        for(int i=0;i<count;i++){
            var bytes=in.readNBytes(in.readUnsignedShort());
            if(i<history.sent.size())compare("wire",HexFormat.of().formatHex(bytes),
                HexFormat.of().formatHex(history.sent.get(i)));
        }
        calls+=history.sent.size();
    }

    void scenario(DataInputStream in,Path dir)throws Exception{
        int kind=in.readShort(),mode=in.readUnsignedByte(),id=in.readInt();
        String label="freight-"+kind+"-"+mode;
        Time.clear();
        Time.time=0;
        Time.delta=1;
        CheckWorldSave.load(dir.resolve(label+".msav"));
        var u=Groups.unit.getByID(id);
        var processor=Vars.world.build(14,14);
        if(processor==null||u==null||u.type.id!=kind||(u.health>0)!=(mode>=3))
            throw new AssertionError(label+" setup");
        if(mode>=3)u.killed();
        arc.math.Mathf.rand.setSeed(9811+cases);
        for(int tick=0;tick<=49;tick++){
            where=label+" t="+tick;
            if(tick>0)Time.update();
            Time.time=1000*(cases+1)+tick+(tick==0?0:88);
            Vars.state.updateId++;
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            if(tick>0)u.update();
            if(u.isAdded()!=(tick<49))throw new AssertionError(where+" landing");
            act(in,u,processor);
            compare("group",(int)in.readShort(),Groups.unit.size());
            compare("ground",in.readShort(),Vars.world.tile(15,20).blockID());
            if(u.isAdded()){
                compare("controller",in.readBoolean(),u.controller() instanceof LogicAI);
                compare("health",in.readFloat(),u.health);
                compare("elevation",in.readFloat(),u.elevation);
                compare("x",in.readFloat(),u.x);
                compare("y",in.readFloat(),u.y);
                compare("clock",in.readFloat(),times.get(id));
                int count=in.readUnsignedByte();
                var hold=u instanceof Payloadc pay?pay.payloads():null;
                int n=hold==null?0:hold.size;
                compare("count",count,n);
                if(n>0)held++;
                for(int j=0;j<count;j++){
                    int cargo=in.readShort();
                    if(j<n){
                        Payload p=hold.get(j);
                        compare("payload",cargo,p instanceof UnitPayload unit?
                            -1-unit.unit.type.id:(int)((BuildPayload)p).block().id);
                    }
                }
            }
            samples++;
        }
        cases++;
    }

    void run(Path dir)throws Exception{
        var field=LExecutor.class.getDeclaredField("unitTimeouts");
        field.setAccessible(true);
        times=(IntFloatMap)field.get(null);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("freight.bin"))))){
            while(in.available()>0)scenario(in,dir);
        }
        System.out.println("Falling freight cases="+cases+" samples="+samples+" calls="+calls+" held="+held);
        if(cases!=45 || samples!=2250 || calls!=26 || held!=756 || !errors.isEmpty())throw new AssertionError(errors);
    }

    public static void main(String[] args)throws Exception{
        Path dir=Path.of(args[0]);
        Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods=new mindustry.mod.Mods();
        Vars.collisions=new mindustry.entities.EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        new CheckFallingFreight().run(dir);
        new CheckFallingEntry(new CheckFallingFreight()).checkAll(dir);
        System.out.println("OK falling freight build="+Version.buildString()+" cases=45 samples=2250");
    }
}
