import arc.Events;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.io.JsonIO;
import mindustry.net.Net;
import mindustry.world.Tile;

/** Compare complete headless updates with objectives that observe this
 * tick's team work and change the permission to end the round. */
public final class CheckObjectiveTurns {
    static final List<Integer> calls=new ArrayList<>();
    static int errors,first,immediate,next,messages;

    public static void main(String[] args)throws Exception{
        CheckEditorTick.init();
        Vars.net=new Net(null){
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public void send(Object message, boolean reliable){
                if(message instanceof UnitSpawnCallPacket)calls.add(100);
                else if(message instanceof CompleteObjectiveCallPacket p)calls.add(p.index);
                else if(message instanceof UpdateGameOverCallPacket)calls.add(101);
            }
        };
        Events.on(EventType.GameOverEvent.class,e->Call.updateGameOver(e.winner));
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"objective-turns.bin"))))){
            for(int n=0;n<96;n++)run(in,n);
            if(in.read()!=-1)throw new AssertionError("trailing objective timing bytes");
        }
        System.out.println("OK objective turns build="+Version.buildString()+
            " cases=96 ticks=288 first="+first+" immediate="+immediate+" second="+next+" calls="+messages);
        if(errors!=0)throw new AssertionError(errors+" different objective turns");
        CheckHostileClock.run(args[0]);
        CheckCoreClock.run(args[0]);
    }

    static void run(DataInputStream in,int n)throws Exception{
        Groups.clear();
        Vars.state=new GameState();
        Vars.state.set(GameState.State.playing);
        Vars.indexer=new BlockIndexer();
        Vars.state.wave=3;
        Vars.state.wavetime=900;
        Time.clear();
        Time.setInternalTime(0);
        Time.time=0;
        Time.delta=1;
        Vars.state.rules=JsonIO.read(Rules.class,CheckObjectives.string(in));
        var r=Vars.state.rules;
        int mode=in.readUnsignedByte();
        var team=r.defaultTeam;
        var core=Vars.content.block(in.readShort());
        var unit=Vars.content.unit(in.readShort());
        var item=Vars.content.item(in.readShort());
        team.rules().fillItems=(mode&1)!=0;
        team.rules().prebuildAi=(mode&2)!=0;
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var tile=Vars.world.tile(9,20);
        tile.setBlock(core,team,0);
        tile.build.onProximityUpdate();
        Vars.indexer.addIndex(tile);
        CheckPathfinder.pack();
        for(int tick=1;tick<=3;tick++){
            calls.clear();
            Vars.logic.update();
            int flags=0;
            for(int i=0;i<4;i++)if(r.objectives.get(i).isCompleted())flags|=1<<i;
            boolean over=Vars.state.gameOver;
            int stock=team.items().get(item), count=team.data().countType(unit);
            int rustStock=in.readInt(), rustCount=in.readInt(), rustMask=in.readUnsignedByte();
            boolean gate=in.readBoolean(), done=in.readBoolean();
            var rust=new ArrayList<Integer>();
            for(int m=in.readUnsignedByte();m>0;m--)rust.add(in.readUnsignedByte());
            if(tick==1)first+=Integer.bitCount(flags);
            if(tick==1 && over)immediate++;
            if(tick==2 && over)next++;
            messages+=calls.size();
            if(rustStock!=stock || rustCount!=count || rustMask!=flags || gate!=r.canGameOver ||
               done!=over || !calls.equals(rust)){
                if(errors++<12)System.err.println("case="+n+" tick="+tick+" core="+core.name+
                    " stock="+rustStock+"/"+stock+" count="+rustCount+"/"+count+" flags="+rustMask+"/"+flags+
                    " gate="+gate+"/"+r.canGameOver+" over="+done+"/"+over+" calls="+rust+"/"+calls);
            }
        }
    }
}
