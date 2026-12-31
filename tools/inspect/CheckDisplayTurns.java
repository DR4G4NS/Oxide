import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.Tile;
import mindustry.world.blocks.logic.TileableLogicDisplay.TileableLogicDisplayBuild;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;

/** Read the shared display dimensions and per-root counters through a world processor. */
public final class CheckDisplayTurns {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int trial,tick,frames,linked,wide,separate;

    static void replay(String source,DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        Vars.state=new GameState();
        Vars.state.rules.waves=false;
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32);
        for(int y=0;y<32;y++)for(int x=0;x<32;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        int[] at={10<<16|13,10<<16|14,11<<16|13,12<<16|13,12<<16|14,13<<16|13,21<<16|13};
        for(int i=0;i<at.length;i++){
            int index=in.readUnsignedByte();
            var t=Vars.world.tile(at[index]);
            t.setBlock(Vars.content.block(index==6?443:439),Team.get(in.readUnsignedByte()),0);
            t.build.placed();
        }
        Vars.world.setGenerating(false);
        for(int p:at)Vars.world.tile(p).build.updateProximity();
        var logic=(LogicBuild)Vars.world.tile(at[6]).build;
        logic.updateCode(source);
        if(logic.executor.instructions.length!=9)throw new AssertionError("unexpected instruction count");
        var bridge=Vars.world.tile(at[2]);
        for(tick=0;tick<192;tick++){
            int edit=in.readUnsignedByte();
            if(edit==0)bridge.setAir();
            if(edit==1||edit==2){
                bridge.setBlock(Vars.content.block(439),Team.get(edit),0);
                bridge.build.placed();
            }
            Time.delta=1;
            Time.update();
            Vars.state.tick=Time.time;
            Vars.state.updateId=++frames;
            Groups.build.update();
            for(String name:new String[]{"sizeX","sizeY","span","first","last"}){
                float jar=(float)logic.executor.optionalVar(name).num(),rust=in.readFloat();
                if(jar!=rust && errors.merge(name,1,Integer::sum)<=2)
                    System.err.println("case="+trial+" tick="+tick+" "+name+" jar="+jar+" oxide="+rust);
            }
            if(logic.executor.optionalVar("span").num()>20)linked++;
            if(logic.executor.optionalVar("sizeX").num()==52)wide++;
            if(logic.executor.optionalVar("first").num()!=logic.executor.optionalVar("last").num())separate++;
        }
    }

    static void corners(DataInputStream in)throws Exception{
        int[] position={10<<16|14,11<<16|13,12<<16|14,11<<16|15};
        var buffer=new arc.struct.LongSeq();
        for(int n=0;n<24;n++){
            Groups.clear();
            Vars.state=new GameState();
            Vars.indexer=new BlockIndexer();
            Vars.world.resize(32,32).fill();
            var panels=new TileableLogicDisplayBuild[3];
            for(int i=0;i<3;i++){
                var tile=Vars.world.tile(in.readInt());
                tile.setBlock(Vars.content.block(439),Team.sharded,0);
                panels[i]=(TileableLogicDisplayBuild)tile.build;
                int count=switch(tile.pos()){
                    case 10<<16|14 -> 1;
                    case 12<<16|14 -> 4;
                    case 11<<16|13 -> 2;
                    case 11<<16|15 -> 8;
                    case 11<<16|14 -> 7;
                    default -> throw new AssertionError("unexpected panel");
                };
                for(int k=0;k<count;k++)panels[i].draw(buffer);
            }
            Groups.build.update();
            var a=(TileableLogicDisplayBuild)Vars.world.tile(position[n/6]).build;
            var b=(TileableLogicDisplayBuild)Vars.world.tile(position[(n/6+1)%4]).build;
            for(int edit=0;edit<2;edit++){
                if(edit==1)Vars.world.tile(11,14).setAir();
                a.draw(buffer);
                sample(n,b,in);
            }
            Groups.build.update();
            for(var p:panels)if(p.isAdded())sample(n,p,in);
        }
    }

    static void sample(int n,Building panel,DataInputStream in)throws Exception{
        int rust=in.readInt(),jar=(int)panel.sense(LAccess.operations);
        if(rust!=jar && errors.merge("corners",1,Integer::sum)<=3)
            System.err.println("corner="+n+" jar="+jar+" oxide="+rust);
    }

    // Build the entire bank before indexing neighbours, as on a map
    // load. The identities serve as fixture inputs and the final counter
    // is the value to compare. No root or adjacency list is supplied.
    static void existing(Path path)throws Exception{
        try(var out=new DataOutputStream(Files.newOutputStream(path))){
            var buffer=new arc.struct.LongSeq();
            for(int n=0;n<64;n++){
                Groups.clear();
                Vars.state=new GameState();
                Vars.indexer=new BlockIndexer();
                Vars.world.setGenerating(true);
                Vars.world.resize(32,32).fill();
                var tiles=new Tile[]{Vars.world.tile(11,14),Vars.world.tile(10,14),Vars.world.tile(11,13)};
                for(var t:tiles){
                    t.setBlock(Vars.content.block(439),Team.sharded,0);
                    out.writeInt(System.identityHashCode(t.build));
                }
                Vars.world.setGenerating(false);
                for(int i=0;i<tiles.length;i++){
                    var panel=(TileableLogicDisplayBuild)tiles[i].build;
                    panel.updateProximity();
                    for(int k=0;k<=i;k++)panel.draw(buffer);
                }
                Groups.build.update();
                out.writeInt((int)tiles[0].build.sense(LAccess.operations));
            }
        }
    }

    public static void main(String[] args)throws Exception{
        CheckBuilderOrders.setup();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(
                Path.of(args[0],"display-turns.bin"))))){
            String source=in.readUTF();
            for(trial=0;trial<28;trial++)replay(source,in);
            corners(in);
            if(in.read()!=-1)throw new AssertionError("unexpected trailing data");
        }
        existing(Path.of(args[0],"display-identity.bin"));
        if(!errors.isEmpty())throw new AssertionError(errors);
        System.out.println("OK displays build="+Version.buildString()+" layouts="+trial+" steps="+frames+
            " linked="+linked+" pairs="+wide+" separate="+separate+" corners=24 existing=64");
    }
}
