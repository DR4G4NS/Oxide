import arc.Core;
import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.game.MapObjectives.TimerObjective;
import mindustry.gen.*;
import mindustry.io.JsonIO;
import mindustry.logic.GlobalVars;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;
import mindustry.world.modules.ItemModule;

/** Update the real objective graph. Compare completion order and timers,
 * script side effects, generated Call packets and in-progress Rules JSON. */
public final class CheckObjectives {
    static int cases,ticks,completionPackets,flagPackets,states,reloads,errors;
    static String label;
    static boolean failed;
    static java.lang.reflect.Field countup;
    static void mismatch(String error){
        if(!failed&&++errors<=20)System.err.println(label+" "+error);
        failed=true;
    }
    static String string(DataInputStream data)throws Exception{
        if(!data.readBoolean())throw new IOException("missing string");
        return data.readUTF();
    }
    static Set<String> flags(Rules r){
        var names=new TreeSet<String>();
        for(var name:r.objectiveFlags)names.add(name);
        return names;
    }
    static void core(Team team){
        var b=(CoreBuild)Blocks.coreShard.newBuilding();
        b.team=team;
        b.items=new ItemModule();
        team.cores().add(b);
    }
    static float timer(Rules r,int index)throws Exception{
        var o=r.objectives.get(index);
        return o instanceof TimerObjective?countup.getFloat(o):0f;
    }
    static void test(DataInputStream data)throws Exception{
        failed=false;
        Groups.clear();
        Vars.state=new GameState();
        Vars.world.resize(32,32).fill();
        Rules r=JsonIO.read(Rules.class,string(data));
        Vars.state.rules=r;
        Team team=r.defaultTeam,wave=r.waveTeam;
        core(team);core(wave);core(Team.get(3));
        for(int[] xy:new int[][]{{14,18},{10,9},{12,18}})Vars.world.tile(xy[0],xy[1]).setBlock(Blocks.router,wave);
        int size=r.objectives.all.size;
        if(size!=25)throw new AssertionError("objective count "+size);
        cases++;
        for(int tick=1;tick<=108;tick++){
            label="case="+cases+" tick="+tick;
            ticks++;
            Time.delta=data.readFloat();
            team.items().set(Items.lead,Math.min(24,tick*3));
            Vars.state.stats.coreItemCount.put(Items.copper,tick/4);
            Vars.state.stats.placedBlockCount.put(Blocks.router,tick/6);
            Vars.state.stats.enemyUnitsDestroyed=tick/8;
            if(tick==4||tick==11)team.data().updateCount(UnitTypes.dagger,1);
            switch(tick){
                case 9->Vars.world.build(14,18).team=team;
                case 13->Vars.world.tile(10,9).setAir();
                case 24->Vars.world.tile(12,18).setAir();
                case 28->wave.cores().clear();
            }
            boolean[] prior=new boolean[size];
            for(int i=0;i<size;i++)prior[i]=r.objectives.get(i).isCompleted();
            r.objectives.update();
            var expected=new ArrayList<Integer>();
            var received=new ArrayList<Integer>();
            for(int i=0;i<size;i++)if(!prior[i]&&r.objectives.get(i).isCompleted())expected.add(i);
            for(int n=data.readUnsignedShort();n>0;n--){
                int length=data.readUnsignedShort()-1;
                int code=data.readUnsignedByte();
                var frame=new DataInputStream(new ByteArrayInputStream(data.readNBytes(length)));
                if(code==32){
                    var packet=new CompleteObjectiveCallPacket();
                    packet.read(Reads.get(frame),length);
                    packet.handled();
                    received.add(packet.index);completionPackets++;
                }else if(code==113){
                    var packet=new SetFlagCallPacket();
                    packet.read(Reads.get(frame),length);
                    packet.handled();
                    if(r.objectiveFlags.contains(packet.flag)!=packet.add)mismatch("flag packet "+packet.flag);
                    flagPackets++;
                }else throw new IOException("unexpected objective packet "+code);
                if(frame.available()!=0)throw new IOException("incomplete Call read");
            }
            if(!expected.equals(received))mismatch("completions Rust="+received+" JAR="+expected+" flags="+flags(r));
            for(int i=0;i<size;i++){
                if(data.readBoolean()!=r.objectives.get(i).isCompleted())mismatch("completed "+i);
                float elapsed=data.readFloat();
                if(timer(r,i)!=elapsed)mismatch("timer "+i+" Rust="+elapsed+" JAR="+timer(r,i));
                states++;
            }
            var actual=new TreeSet<String>();
            for(int n=data.readUnsignedShort();n>0;n--)actual.add(string(data));
            if(!actual.equals(flags(r)))mismatch("flags Rust="+actual+" JAR="+flags(r));
            if(data.readBoolean()){
                var copy=JsonIO.read(Rules.class,string(data));
                if(!flags(copy).equals(flags(r))||copy.objectives.all.size!=size)mismatch("reload flags or count");
                for(int i=0;i<size;i++){
                    var a=copy.objectives.get(i);
                    var b=r.objectives.get(i);
                    if(a.getClass()!=b.getClass()||a.isCompleted()!=b.isCompleted()||a.editorX!=b.editorX||a.editorY!=b.editorY||
                        !Objects.equals(a.details,b.details)||timer(copy,i)!=timer(r,i)||a.parents.size!=b.parents.size||
                        !Objects.equals(a.completionLogicCode,b.completionLogicCode))mismatch("reload slot "+i);
                }
                Vars.state.rules=r=copy;
                reloads++;
            }
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        countup=TimerObjective.class.getDeclaredField("countup");
        countup.setAccessible(true);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"objectives.bin"))))){
            for(int i=0;i<16;i++)test(in);
            if(in.read()!=-1)throw new IOException("extra trace data");
        }
        if(errors>0)throw new AssertionError(errors+" objective cases failed");
        System.out.println("OK objectives build="+Version.buildString()+" cases="+cases+" ticks="+ticks+" completions="+completionPackets+" flags="+flagPackets+" states="+states+" reloads="+reloads);
    }
}
