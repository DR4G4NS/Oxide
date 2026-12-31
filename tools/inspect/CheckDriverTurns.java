import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.blocks.distribution.MassDriver.MassDriverBuild;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;

/** Reloads, request queues, stock, processor readings and in-flight bolts by frame. */
public final class CheckDriverTurns {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int trial,tick,steps,stock,empty,flights;
    static void check(String name,float rust,float actual) {
        if (Float.compare(rust,actual)!=0 && errors.merge(name,1,Integer::sum)<=2)
            System.err.println("case="+trial+" tick="+tick+" "+name+" Rust="+rust+" JAR="+actual);
    }

    static void replay(String code,DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        int[] pos={8<<16|14,24<<16|14,16<<16|17};
        var sites=new Building[3];
        for(int i=0;i<sites.length;i++){
            int j=in.readUnsignedByte();
            var tile=Vars.world.tile(pos[j]);
            tile.setBlock(Vars.content.block(j==2?443:271),Team.sharded,0);
            sites[j]=tile.build;
            tile.build.placed();
        }
        Vars.world.setGenerating(false);
        for(var b:sites) b.updateProximity();
        var drivers=new MassDriverBuild[]{(MassDriverBuild)sites[0],(MassDriverBuild)sites[1]};
        drivers[0].link=pos[1];
        var logic=(LogicBuild)sites[2];
        logic.updateCode(code);
        if (logic.executor.instructions.length!=8) throw new AssertionError("processor");
        Time.setInternalTime(0);
        for(tick=0;tick<480;tick++){
            Time.delta=in.readFloat();
            Time.update();
            Vars.state.updateId++;
            for(var d:drivers) {
                d.power.status=in.readFloat();
                d.enabled=in.readBoolean();
            }
            Groups.build.update();
            Groups.bullet.updatePhysics();
            Groups.bullet.update();
            for(var key:new String[]{"remaining","delivered","reloaded"})
                check(key,in.readFloat(),(float)logic.executor.optionalVar(key).num());
            stock+=(int)logic.executor.optionalVar("delivered").num();
            if (logic.executor.optionalVar("remaining").num()==0) empty++;
            for(var d:drivers){
                check("inventory",in.readInt(),d.items.total());
                check("phase",in.readUnsignedByte(),d.state.ordinal());
                check("reload",in.readFloat(),d.reloadCounter);
                check("rotation",in.readFloat(),d.rotation);
                check("queue",in.readInt(),d.waitingShooters.size);
            }
            check("projectiles",in.readInt(),Groups.bullet.size());
            flights+=Groups.bullet.size();
            steps++;
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"driver-turns.bin"))))) {
            String code=in.readUTF();
            for(trial=0;trial<12;trial++) replay(code,in);
            if(in.read()!=-1) throw new AssertionError("trailing drivers");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK driver turns build="+Version.buildString()+" layouts="+trial+" steps="+steps+
            " delivered="+stock+" empty="+empty+" flights="+flights);
    }
}
