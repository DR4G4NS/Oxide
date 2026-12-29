import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Blocks;
import mindustry.content.UnitTypes;
import mindustry.core.GameState;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.io.JsonIO;
import mindustry.net.Net;
import mindustry.world.Tile;

/** Read the Rust packet with the generated codec. Observe NetServer at
 * the same point in ServerLauncher's ordinary listener order. */
final class CheckHostileClock {
    static StateSnapshotCallPacket sent;

    static int count(){
        return Groups.unit.count(u->u.team==Vars.state.rules.waveTeam && u.isEnemy());
    }

    static void run(String path)throws Exception{
        var saved=Vars.net;
        Vars.net=new Net(null){
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public void send(Object message,boolean reliable){
                if(message instanceof StateSnapshotCallPacket p){
                    if(reliable || sent!=null)throw new AssertionError("state transport");
                    sent=p;
                }
            }
        };
        int changes=0,errors=0,paused=0,total=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(path,"hostile-clock.bin"))))){
            for(int n=0;n<64;n++){
                Groups.clear();
                Vars.state=new GameState();
                Vars.indexer=new BlockIndexer();
                Vars.state.wave=3;
                Vars.state.wavetime=900;
                Time.clear();
                Time.setInternalTime(0);
                Time.time=0;
                Time.delta=1;
                Vars.state.rules=JsonIO.read(Rules.class,CheckObjectives.string(in));
                Team wave=Vars.state.rules.waveTeam;
                int initial=in.readUnsignedByte();
                boolean pause=in.readBoolean();
                for(int y=0;y<40;y++)for(int x=0;x<40;x++)
                    Vars.world.tiles.set(x,y,new Tile(x,y,x==16 && y==16?21:33,0,0));
                var tile=Vars.world.tile(9,20);
                tile.setBlock(Blocks.coreShard,Team.sharded,0);
                tile.build.onProximityUpdate();
                Vars.indexer.addIndex(tile);
                CheckPathfinder.pack();
                if(initial!=0){
                    var u=(initial==1?UnitTypes.mono:UnitTypes.dagger).spawn(wave,128,128);
                    u.drownTime=initial==2?.9989f:0;
                }
                for(int tick=1;tick<=6;tick++){
                    Vars.state.set(pause && (tick==2 || tick==3)?GameState.State.paused:GameState.State.playing);
                    int before=count();
                    Vars.logic.update();
                    int after=count();
                    sent=null;
                    Vars.netServer.writeStateSnapshot();
                    if(before!=after)changes++;
                    if(sent.paused)paused++;
                    total+=sent.enemies;
                    int swarm=in.readInt();
                    var rust=new StateSnapshotCallPacket();
                    rust.read(Reads.get(in),in.readUnsignedShort());
                    rust.handled();
                    if(before!=sent.enemies || swarm!=after || rust.enemies!=sent.enemies || rust.wave!=sent.wave ||
                       rust.waveTime!=sent.waveTime || rust.paused!=sent.paused || rust.gameOver!=sent.gameOver ||
                       !Arrays.equals(rust.coreData,sent.coreData)){
                        if(errors++<8)System.err.println("case="+n+" tick="+tick+" start="+before+
                            " live="+swarm+"/"+after+" enemies="+rust.enemies+"/"+sent.enemies+
                            " paused="+rust.paused+"/"+sent.paused+" timer="+rust.waveTime+"/"+sent.waveTime+
                            " cores="+Arrays.toString(rust.coreData)+"/"+Arrays.toString(sent.coreData));
                    }
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing enemy clock bytes");
        }
        Vars.net=saved;
        System.out.println("Wave count cases=64 snapshots=384 changes="+changes+" paused="+paused+" total="+total);
        if(errors!=0)throw new AssertionError(errors+" different snapshots");
    }
}
