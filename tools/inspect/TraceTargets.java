import java.io.*;
import java.util.*;
import mindustry.Vars;
import mindustry.gen.Building;
import mindustry.world.meta.*;

/** Read strategic eligibility at the same instant as live factory sensors.
 * The projected status of a partial input varies over a 30-tick period. */
final class TraceTargets {
    static int visits,eligible;
    static final Map<String,Integer> differences=new TreeMap<>();

    static void advance(int step){
        if(step==1)Vars.state.tick=0;
        Vars.state.tick+=arc.util.Time.delta;
    }

    static void sample(DataInputStream in,Building b,String label)throws IOException{
        boolean rust=in.readBoolean();
        var flags=b.block.flags;
        if(!b.block.targetable || !(flags.contains(BlockFlag.factory) || flags.contains(BlockFlag.drill) ||
            flags.contains(BlockFlag.generator) || flags.contains(BlockFlag.reactor) ||
            flags.contains(BlockFlag.launchPad)))return;
        boolean jar=(b.items!=null && b.items.any()) || b.status()!=BlockStatus.noInput;
        visits++;
        if(jar)eligible++;
        if(rust!=jar){
            var key=b.block.name+" "+b.status();
            if(differences.merge(key,1,Integer::sum)==1)System.err.println(label+" Rust="+rust+
                " JAR="+jar+" status="+b.status()+" items="+(b.items==null?0:b.items.total())+
                " efficiency="+b.efficiency+" consuming="+b.shouldConsume()+" tick="+Vars.state.tick);
        }
    }

    static void report(int count,int active){
        System.out.println("Strategic production samples="+visits+" eligible="+eligible);
        if(visits!=count || eligible!=active)throw new AssertionError("production coverage changed");
        if(!differences.isEmpty())throw new AssertionError("different production targets "+differences);
    }
}
