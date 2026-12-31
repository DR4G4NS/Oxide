import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.*;
import mindustry.core.GameState;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.io.JsonIO;
import mindustry.net.Net;
import mindustry.world.Tile;

/** Compare the generated coreData for both stable and changing membership,
 * including neutral cores, pause, upgrades and the high half of Team.all. */
final class CheckCoreClock {
    static StateSnapshotCallPacket sent;

    static void place(Team team,int x,int y,boolean wall){
        var tile=Vars.world.tile(x,y);
        tile.setBlock(wall?Blocks.copperWall:Blocks.coreShard,team,0);
        tile.build.onProximityUpdate();
        Vars.indexer.addIndex(tile);
        if(!wall)for(int i:new int[]{0,8,21})team.items().set(Vars.content.item(i),37+team.id+i);
    }


    static void coreless(DataInputStream in)throws Exception{
        int packets=0, modules=0, mismatches=0, bytes=0;
        for(int id:new int[]{0,1,2,3,128,255})for(int flags=0;flags<8;flags++){
            Vars.world.setGenerating(true);
            Groups.clear();
            Vars.state=new GameState();
            Vars.indexer=new BlockIndexer();
            Vars.world.resize(40,40).fill();
            var team=Team.get(id);
            var rules=Vars.state.rules;
            rules.waves=(flags&1)!=0;
            rules.pvp=(flags&2)!=0;
            rules.waveTimer=false;
            rules.canGameOver=false;
            if((flags&4)!=0)place(team,16,16,true);
            Vars.world.setGenerating(false);
            for(int step=0;step<7;step++){
                if(step==2)place(team,9,20,false);
                if(step==5)Vars.world.tile(9,20).setAir();
                boolean paused=step==0||step==2||step==3||step==5;
                Vars.state.set(paused?GameState.State.paused:GameState.State.playing);
                if(!paused)Vars.state.teams.updateTeamStats();
                sent=null;
                Vars.netServer.writeStateSnapshot();
                var rust=new StateSnapshotCallPacket();
                rust.read(Reads.get(in),in.readUnsignedShort());
                rust.handled();
                if(!Arrays.equals(rust.coreData,sent.coreData)&&mismatches++<3){
                    System.err.println("empty map team="+id+" flags="+flags+" step="+step+
                        " Oxide="+Arrays.toString(rust.coreData)+" JAR="+Arrays.toString(sent.coreData));
                }
                packets++;
                modules+=sent.coreData[0]&255;
                bytes+=sent.coreData.length;
            }
        }
        System.out.println("Coreless layouts=48 packets="+packets+" modules="+modules+
            " bytes="+bytes+" differences="+mismatches);
        if(packets!=336 || modules!=100 || bytes!=2436 || mismatches!=0)
            throw new AssertionError("coreless snapshots "+mismatches);
    }

    static void run(String path)throws Exception{
        var saved=Vars.net;
        Vars.net=new Net(null){
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public void send(Object message,boolean reliable){
                if(message instanceof StateSnapshotCallPacket p){
                    if(reliable || sent!=null)throw new AssertionError("coreData transport");
                    sent=p;
                }
            }
        };
        int errors=0,missing=0,copies=0;
        int[] totals=new int[5];
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(path,"core-clock.bin"))))){
            for(int n=0;n<72;n++){
                Vars.world.setGenerating(true);
                Groups.clear();
                Vars.state=new GameState();
                Vars.indexer=new BlockIndexer();
                Vars.state.wavetime=900;
                Time.clear();
                Time.setInternalTime(0);
                Time.time=0;
                Time.delta=1;
                Vars.state.rules=JsonIO.read(Rules.class,CheckObjectives.string(in));
                var team=Team.get(in.readUnsignedByte());
                int mode=in.readUnsignedByte();
                for(int y=0;y<40;y++)for(int x=0;x<40;x++)
                    Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
                place(Team.sharded,9,20,false);
                switch(mode){
                    case 1 -> place(team,16,16,true);
                    case 2 -> UnitTypes.mono.spawn(team,128,128);
                    case 3 -> place(team,25,28,false);
                    case 4,5 -> place(team,30,15,false);
                }
                CheckPathfinder.pack();
                Vars.world.setGenerating(false);
                for(int tick=1;tick<=5;tick++){
                    Vars.state.set(tick==3 || tick==4?GameState.State.paused:GameState.State.playing);
                    Vars.logic.update();
                    sent=null;
                    Vars.netServer.writeStateSnapshot();
                    int cores=in.readUnsignedByte();
                    var rust=new StateSnapshotCallPacket();
                    rust.read(Reads.get(in),in.readUnsignedShort());
                    rust.handled();
                    totals[tick-1]+=sent.coreData[0]&255;
                    copies+=sent.coreData.length;
                    if(team.cores().size!=0 && !Vars.state.teams.present.contains(team.data()))missing++;
                    if(cores!=team.cores().size || !Arrays.equals(rust.coreData,sent.coreData)){
                        if(errors++<8)System.err.println("case="+n+" team="+team.id+
                            " mode="+mode+" t="+tick+" cores="+cores+"/"+team.cores().size+
                            " bytes="+Arrays.toString(rust.coreData)+"/"+Arrays.toString(sent.coreData));
                    }
                }
            }
            Vars.world.setGenerating(true);
            Groups.clear();
            Vars.state=new GameState();
            Vars.indexer=new BlockIndexer();
            Vars.world.resize(80,80).fill();
            for(int i=0;i<256;i++){
                place(Team.get(i),2+i%16*4,2+i/16*4,false);
                if(i<254)continue;
                Vars.state.teams.updateTeamStats();
                sent=null;
                Vars.netServer.writeStateSnapshot();
                var rust=new StateSnapshotCallPacket();
                rust.read(Reads.get(in),in.readUnsignedShort());
                rust.handled();
                copies+=sent.coreData.length;
                if(!Arrays.equals(rust.coreData,sent.coreData))
                    throw new AssertionError("core modules "+(i+1)+" lengths "+rust.coreData.length+"/"+sent.coreData.length);
            }
            coreless(in);
            if(in.read()!=-1)throw new AssertionError("trailing core-clock bytes");
        }finally{
            Vars.net=saved;
        }
        System.out.println("Core clock cases=73 packets=362 pending="+missing+" modules="+Arrays.toString(totals)+" bytes="+copies);
        if(errors!=0)throw new AssertionError(errors+" different core inventories");
    }
}
