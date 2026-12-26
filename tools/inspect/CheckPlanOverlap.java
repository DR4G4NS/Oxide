import arc.Events;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.*;

/** Replay the game's event listeners for both construction and payloads. */
public final class CheckPlanOverlap {
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Vars.logic=new Logic();
        int cases=0,removed=0;
        for(boolean drop:new boolean[]{false,true}){
            try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"plan-overlap.bin"))))){
                while(in.available()>0){
                    var build=Vars.content.block(in.readShort());
                    var planned=Vars.content.block(in.readShort());
                    var pos=Vars.world.tile(20,20);
                    pos.setBlock(build,Team.crux,0);
                    var own=Team.crux.data().plans;
                    var other=Team.sharded.data().plans;
                    own.clear();
                    other.clear();
                    for(short x=11;x<=29;x++)for(short y=11;y<=29;y++){
                        own.addLast(new Teams.BlockPlan(x,y,(short)0,planned,null));
                        other.addLast(new Teams.BlockPlan(x,y,(short)0,planned,null));
                    }
                    if(drop)Events.fire(new EventType.PayloadDropEvent(null,pos.build));
                    else Events.fire(new EventType.BlockBuildEndEvent(pos,null,Team.crux,false,null));
                    int kept=in.readInt();
                    String key=build.name+" upon "+planned.name+" drop="+drop;
                    if(own.size!=kept||other.size!=361)
                        throw new AssertionError(key+" Oxide="+kept+" JAR="+own.size+" other="+other.size);
                    for(var plan:own){
                        if(plan.x!=in.readShort()||plan.y!=in.readShort()||plan.removed)
                            throw new AssertionError(key+" retained wrong plan");
                    }
                    cases++;
                    removed+=361-kept;
                }
            }
        }
        System.out.println("OK plan overlap build="+Version.buildString()+" cases="+cases+" removed="+removed);
    }
}
