import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Items;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;
import mindustry.world.blocks.payloads.*;
import mindustry.world.blocks.payloads.PayloadBlock.PayloadBlockBuild;
import mindustry.world.blocks.payloads.PayloadLoader.PayloadLoaderBuild;
import mindustry.world.blocks.payloads.PayloadMassDriver.PayloadDriverBuild;

/** A single container goes through two powered drivers and unloads into a processor. */
public final class CheckContainerRoute {
    static int trial,tick,received,steps;
    static final int[] samples=new int[5];
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static void check(String key,float rust,float actual) {
        if(Float.compare(rust,actual)!=0 && errors.merge(key,1,Integer::sum)<=2)
            System.err.println("case="+trial+" tick="+tick+" "+key+" Rust="+rust+" JAR="+actual);
    }

    static void replay(DataInputStream in)throws Exception {
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        Vars.emptyTile=Vars.world.tile(0,0);
        var program=in.readUTF();
        var sites=new Building[6];
        for(int i=0;i<sites.length;i++){
            int j=in.readUnsignedByte();
            var type=Vars.content.block(in.readShort());
            var t=Vars.world.tile(in.readInt());
            t.setBlock(type,Team.sharded,0);
            sites[j]=t.build;
            t.build.placed();
        }
        Vars.world.setGenerating(false);
        for(var b:sites)b.updateProximity();
        var loader=(PayloadLoaderBuild)sites[0];
        var cargo=new BuildPayload(Vars.content.block(345),Team.sharded);
        cargo.build.items.add(Items.graphite,282);
        loader.items.add(Items.graphite,36);
        if(!loader.acceptPayload(loader,cargo))throw new AssertionError("rejected container");
        loader.handlePayload(loader,cargo);
        ((PayloadDriverBuild)sites[1]).link=sites[2].pos();
        var logic=(LogicBuild)sites[5];
        logic.updateCode(program);
        if(logic.executor.instructions.length!=8)throw new AssertionError("processor");
        Time.time=240;
        Time.setInternalTime(240);
        for(tick=0;tick<1080;tick++){
            Time.delta=in.readFloat();
            Time.update();
            Vars.state.updateId++;
            for(int i=0;i<4;i++){
                sites[i].enabled=in.readBoolean();
                sites[i].power.status=in.readFloat();
            }
            Groups.build.update();
            for(var key:new String[]{"stock","loaded","sent","delivered"})
                check(key,in.readFloat(),(float)logic.executor.optionalVar(key).num());
            for(int i=0;i<5;i++){
                var t=(PayloadBlockBuild<?>)sites[i];
                int contents=t.payload instanceof BuildPayload b?b.build.items.total():-1;
                check("contents"+i,in.readInt(),contents);
                check("stock"+i,in.readInt(),t.items==null?0:t.items.total());
                check("x"+i,in.readFloat(),t.payVector.x);
                check("y"+i,in.readFloat(),t.payVector.y);
                if(contents>=0)samples[i]++;
                if(t instanceof PayloadDriverBuild d){
                    check("charge"+i,in.readFloat(),d.charge);
                    check("length"+i,in.readFloat(),d.payLength);
                    check("armed"+i,in.readBoolean()?1:0,d.loaded?1:0);
                }
            }
            steps++;
        }
        int delivered=(int)logic.executor.optionalVar("delivered").num();
        if(delivered!=300) throw new AssertionError("delivered "+delivered);
        received+=delivered;
    }

    public static void main(String[] args)throws Exception {
        Version.init();
        CheckTerrain.init();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"container-route.bin"))))) {
            for(trial=0;trial<8;trial++)replay(in);
            if(in.read()!=-1)throw new AssertionError("trailing container route");
        }
        if(!errors.isEmpty())throw new AssertionError(errors);
        System.out.println("OK container routes build="+Version.buildString()+" steps="+steps+
            " received="+received+" locations="+Arrays.toString(samples));
    }
}
