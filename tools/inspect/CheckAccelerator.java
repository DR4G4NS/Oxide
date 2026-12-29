import arc.Core;
import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Blocks;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.blocks.campaign.Accelerator.AcceleratorBuild;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;

/** Authoritative core construction, including the extra storage at completion. */
public final class CheckAccelerator {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int trial,tick,frames,active,ready,limits,saves,hidden;

    static void check(String field,float actual,float rust){
        if(Float.compare(actual,rust)!=0 && errors.merge(field,1,Integer::sum)<=2)
            System.err.println("case="+trial+" tick="+tick+" "+field+" jar="+actual+" oxide="+rust);
    }

    static AcceleratorBuild restore(AcceleratorBuild pad,byte[] bytes)throws IOException{
        var input=new DataInputStream(new ByteArrayInputStream(bytes));
        byte revision=input.readByte();
        if(revision<0 || revision>pad.version())throw new AssertionError("revision "+revision);
        var saved=(AcceleratorBuild)pad.block.newBuilding().create(pad.block,pad.team);
        saved.tile=pad.tile;
        saved.readAll(Reads.get(input),revision);
        if(input.read()!=-1)throw new AssertionError("trailing accelerator data");
        return saved;
    }

    static void checkpoint(AcceleratorBuild pad,DataInputStream in)throws IOException{
        var rust=in.readNBytes(in.readInt());
        var out=new ByteArrayOutputStream();
        out.write(pad.version());
        pad.writeAll(Writes.get(new DataOutputStream(out)));
        var bytes=out.toByteArray();
        check("save bytes", -1, Arrays.mismatch(bytes,rust));
        var original=restore(pad,bytes);
        var loaded=restore(pad,rust);
        check("load progress",original.progress(),loaded.progress());
        check("load efficiency",original.efficiency,loaded.efficiency);
        check("resume progress",original.progress(),in.readFloat());
        check("resume efficiency",original.efficiency,in.readFloat());
        var legacy=Arrays.copyOf(bytes,bytes.length-4);
        legacy[0]=0;
        check("legacy progress",restore(pad,legacy).progress(),0);
        saves++;
    }

    static void replay(String program,DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        Vars.state=new GameState();
        Vars.state.rules.waves=false;
        Team.sharded.rules().cheat=in.readBoolean();
        boolean early=in.readBoolean();
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        var site=Vars.world.tile(12,13);
        var monitor=Vars.world.tile(20,12);
        for(int i=0;i<2;i++){
            boolean observe=early==(i==0);
            var t=observe?monitor:site;
            t.setBlock(Vars.content.block(observe?443:429),Team.sharded,0);
            t.build.placed();
        }
        Vars.world.setGenerating(false);
        var pad=(AcceleratorBuild)site.build;
        var logic=(LogicBuild)monitor.build;
        pad.updateProximity();
        logic.updateProximity();
        logic.updateCode(program);
        if(logic.executor.instructions.length!=6)throw new AssertionError("processor");
        var cost=Blocks.coreNucleus.requirements;
        for(tick=0;tick<480;tick++) {
            Time.delta=in.readFloat();
            Time.update();
            Vars.state.tick=Time.time;
            Vars.state.updateId=trial*480+tick+1;
            pad.power.status=in.readFloat();
            pad.enabled=in.readBoolean();
            int missing=in.readUnsignedByte();
            for(int i=0;i<cost.length;i++)pad.items.set(cost[i].item,cost[i].amount-(i==missing?1:0));
            if(tick==34)pad.applySlowdown(0.5f,34.25f);
            Groups.build.update();
            for(var name:new String[]{"rate","fraction","materials","hidden"})
                check(name,(float)logic.executor.optionalVar(name).num(),in.readFloat());
            if(logic.executor.optionalVar("hidden").num()>0)hidden++;
            check("admission",pad.shouldConsumePower?1:0,in.readBoolean()?1:0);
            check("working",pad.efficiency,in.readFloat());
            check("progress",pad.progress(),in.readFloat());
            check("items",pad.items.total(),in.readInt());
            if(pad.efficiency>0)active++;
            if(pad.isCoreBuilt())ready++;
            for(var item:Vars.content.items()){
                check("capacity",pad.getMaximumAccepted(item),in.readInt());
                limits++;
            }
            if(tick==0||tick==37||tick==95||tick==153||tick==294||tick==361||tick==479)
                checkpoint(pad,in);
            frames++;
        }
    }

    public static void main(String[]args)throws Exception{
        Version.init();
        CheckTerrain.init();
        Core.files=new arc.mock.MockFiles();
        Vars.fogControl=new FogControl();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(
                Path.of(args[0],"accelerator.bin"))))){
            String program=in.readUTF();
            for(trial=0;trial<16;trial++)replay(program,in);
            if(in.read()!=-1)throw new AssertionError("trailing data");
        }
        if(!errors.isEmpty())throw new AssertionError(errors);
        System.out.println("OK accelerator build="+Version.buildString()+" cases="+trial+
            " steps="+frames+" active="+active+" ready="+ready+" limits="+limits+" saves="+saves+" hidden="+hidden);
    }
}
