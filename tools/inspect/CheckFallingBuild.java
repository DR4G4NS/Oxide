import java.io.*;
import java.nio.file.*;
import java.lang.reflect.Field;
import mindustry.Vars;
import mindustry.content.Items;
import mindustry.core.Version;
import mindustry.entities.EntityCollisions;
import mindustry.entities.units.AIController;
import mindustry.gen.Unit;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;

/** Track the actual site through the last controller step. A saved plan can
 * finish, stall on its bill, or be discarded in response to a threat. */
public final class CheckFallingBuild {
    static int steps, plans, construction, completed, copper;
    static Field fraction, total, left;

    static void sample(DataInputStream in,Unit u)throws Exception{
        var plan=u.isAdded()?u.buildPlan():null;
        CheckFallingSave.check("plan",in.readInt(),plan==null?-1:plan.tile().pos());
        CheckFallingSave.check("kind",in.readShort(),plan==null?-1:plan.block.id);
        var tile=Vars.world.tile(18,20);
        int stock=u.team.core().items.get(Items.copper);
        CheckFallingSave.check("site",in.readShort(),tile.block().id);
        CheckFallingSave.check("copper",in.readInt(),stock);
        var site=tile.build instanceof ConstructBuild c?c:null;
        float[] values=site==null?new float[4]:new float[]{
            site.progress,((float[])fraction.get(site))[0],((float[])total.get(site))[0],((int[])left.get(site))[0]
        };
        for(int i=0;i<values.length;i++){
            float actual=in.readFloat();
            if(actual!=values[i])throw new AssertionError(CheckFallingSave.context+
                " bill["+i+"] Rust="+actual+" JAR="+values[i]);
        }
        if(plan!=null)plans++;
        if(site!=null)construction++;
        if(!u.isAdded()){
            if(tile.block().id==216||tile.block().id==217)completed++;
            copper+=stock;
        }
        steps++;
    }

    public static void main(String[] args)throws Exception{
        var dir=Path.of(args[0]);
        Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods=new mindustry.mod.Mods();
        Vars.collisions=new EntityCollisions();
        Vars.fogControl=new mindustry.game.FogControl();
        CheckFallingOrders.target=AIController.class.getDeclaredField("target");
        CheckFallingOrders.fallback=AIController.class.getDeclaredField("fallback");
        CheckFallingOrders.target.setAccessible(true);
        CheckFallingOrders.fallback.setAccessible(true);
        fraction=CheckBuilderOrders.field("accumulator");
        total=CheckBuilderOrders.field("totalAccumulator");
        left=CheckBuilderOrders.field("itemsLeft");
        var failures=new java.util.ArrayList<String>();
        for(int kind:new int[]{35,36,37,58,59,60}){
            for(int path=14;path<20;path++){
                try{CheckFallingOrders.run(dir,kind,path);}
                catch(AssertionError error){failures.add(error.getMessage());}
            }
        }
        if(!failures.isEmpty())throw new AssertionError(String.join("\n",failures));
        new CheckFallingWork().run(dir);
        System.out.println("OK falling build build="+Version.buildString()+" cases="+CheckFallingOrders.cases+
            " ticks="+CheckFallingOrders.ticks+" steps="+steps+" plans="+plans+
            " construction="+construction+" completed="+completed+" copperLeft="+copper);
    }
}
