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
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;
import mindustry.world.blocks.payloads.*;
import mindustry.world.blocks.payloads.Constructor.ConstructorBuild;
import mindustry.world.blocks.payloads.PayloadBlock.PayloadBlockBuild;
import mindustry.world.blocks.payloads.PayloadConveyor.PayloadConveyorBuild;
import mindustry.world.blocks.payloads.PayloadDeconstructor.PayloadDeconstructorBuild;
import mindustry.world.blocks.payloads.PayloadSource.PayloadSourceBuild;

/** Three contiguous payload blocks and a live processor, in twelve placement orders. */
public final class CheckPayloadTurns {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int trial,tick,steps,working;
    static final int[] held=new int[3];
    static void check(String field,float expected,float actual) {
        if(Float.compare(expected,actual)!=0 && errors.merge(field,1,Integer::sum)<=2)
            System.err.println("case="+trial+" tick="+tick+" "+field+" Rust="+expected+" JAR="+actual);
    }

    static void replay(DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        Vars.emptyTile=Vars.world.tile(0,0);
        var content=Vars.content.block(in.readShort());
        Vars.state.rules.planet=content.id==216?mindustry.content.Planets.serpulo:mindustry.content.Planets.erekir;
        String program=in.readUTF();
        var sites=new Building[4];
        for(int i=0;i<sites.length;i++) {
            int j=in.readUnsignedByte();
            var type=Vars.content.block(in.readShort());
            var tile=Vars.world.tile(in.readInt());
            tile.setBlock(type,Team.sharded,0);
            sites[j]=tile.build;
            tile.build.placed();
        }
        Vars.world.setGenerating(false);
        for(var b:sites) b.updateProximity();
        if(sites[0] instanceof PayloadSourceBuild s) {
            s.configBlock=content;
        } else {
            var maker=(ConstructorBuild)sites[0];
            maker.recipe=content;
            for(var stack:content.requirements) maker.items.add(stack.item,2*stack.amount);
        }
        var logic=(LogicBuild)sites[3];
        logic.updateCode(program);
        if (logic.executor.instructions.length!=8) throw new AssertionError("processor");
        Time.time=240;
        Time.setInternalTime(240);
        for(tick=0;tick<180;tick++) {
            Time.delta=in.readFloat();
            Time.update();
            Vars.state.updateId++;
            for(int i=0;i<3;i++) {
                var b=sites[i];
                b.enabled=in.readBoolean();
                float power=in.readFloat();
                if(b.power!=null)b.power.status=power;
            }
            Groups.build.update();
            for(var key:new String[]{"built","moving","arrived","refund"})
                check(key,in.readFloat(),(float)logic.executor.optionalVar(key).num());
            for(int i=0;i<3;i++) {
                var b=sites[i];
                boolean full=b.getPayload()!=null;
                float progress=0;
                if(b instanceof ConstructorBuild maker)progress=maker.progress;
                if(b instanceof PayloadConveyorBuild lane)progress=lane.progress;
                if(b instanceof PayloadDeconstructorBuild sink) {
                    full|=sink.deconstructing!=null;
                    progress=sink.progress;
                    if(progress>0)working++;
                }
                if(full)held[i]++;
                check("cargo"+i,in.readBoolean()?1:0,full?1:0);
                check("progress"+i,in.readFloat(),progress);
                check("stock"+i,in.readInt(),b.items==null?0:b.items.total());
                check("heading"+i,in.readUnsignedByte(),b.rotation);
                if(b instanceof PayloadBlockBuild<?> holder) {
                    check("x"+i,in.readFloat(),holder.payVector.x);
                    check("y"+i,in.readFloat(),holder.payVector.y);
                }
            }
            steps++;
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"payload-turns.bin"))))) {
            int cases=in.readInt();
            for(trial=0;trial<cases;trial++) replay(in);
            if(in.read()!=-1) throw new AssertionError("trailing payloads");
        }
        if(!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK payload turns build="+Version.buildString()+" layouts="+trial+" steps="+steps+
            " send="+held[0]+" moving="+held[1]+" receive="+held[2]+" working="+working);
    }
}
