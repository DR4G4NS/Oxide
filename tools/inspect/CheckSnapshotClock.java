import arc.Core;
import arc.util.*;
import arc.struct.IntSeq;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.*;
import mindustry.net.Administration.Config;

/** Exercise the actual paused update. Count the calls at the serialization
 * boundary, leaving NetServer's timers and health batches in place. */
public final class CheckSnapshotClock {
    static final class Server extends NetServer {
        int states, blocks, entities;
        public void writeStateSnapshot(){states++;}
        public void writeBlockSnapshots(){blocks++;}
        public void writeEntitySnapshotsAll(){entities++;}
    }
    static final TreeMap<Integer,Integer> jar=new TreeMap<>(), rust=new TreeMap<>();
    static final List<Integer> batches=new ArrayList<>(), observed=new ArrayList<>();
    static void collect(IntSeq updates,Map<Integer,Integer> pairs,List<Integer> lengths) {
        lengths.add(updates.size);
        for(int i=0;i<updates.size;i+=2){
            if(pairs.put(updates.get(i),updates.get(i+1))!=null)throw new AssertionError("duplicate position");
        }
    }
    static void init(Path root)throws Exception{
        CheckRoundState.init(root);
        Core.settings.put("blocksync",true);
        Vars.net=new Net(null) {
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public void send(Object packet,boolean reliable){
                if(packet instanceof BuildHealthUpdateCallPacket p)collect(p.buildings,jar,batches);
            }
        };
        Vars.netServer=new Server();
        Vars.state.set(GameState.State.paused);
        Groups.player.add(Vars.player);
    }
    static void damage(DataInputStream in)throws Exception{
        int count=in.readInt();
        for(int i=0;i<count;i++){
            int pos=in.readInt();
            float hp=in.readFloat();
            int op=in.readUnsignedByte();
            var t=Vars.world.tile(pos);
            t.setBlock(Blocks.copperWall,Team.sharded,0);
            for(int sample=1;sample<=2;sample++){
                t.build.health=sample;
                Vars.netServer.buildHealthUpdate(t.build);
            }
            if(op<=1)t.setAir();
            else {
                if(op==2)t.setBlock(Blocks.titaniumWall,Team.sharded,0);
                t.build.health=hp;
            }
        }
        var net=Vars.net;
        Vars.net=CheckRoundState.recipient;
        int n=in.readUnsignedByte();
        for(int i=0;i<n;i++){
            var buf=ByteBuffer.wrap(in.readNBytes(in.readUnsignedShort()));
            var p=(BuildHealthUpdateCallPacket)CheckRoundState.codec.read(buf);
            p.handled();
            if(buf.hasRemaining())throw new AssertionError("health tail");
            collect(p.buildings,rust,observed);
        }
        Vars.net=net;
    }
    static void updates(DataInputStream in)throws Exception {
        var server=(Server)Vars.netServer;
        var key=NetServer.class.getDeclaredField("blockSyncTime");
        key.setAccessible(true);
        var timer=key.get(null);
        var last=Timekeeper.class.getDeclaredField("lastTime");
        last.setAccessible(true);
        int stateAt=-20000, blockAt=-20000;
        int states=0,blocks=0,steps=0;
        while(in.available()>0){
            Config.snapshotInterval.set(in.readInt());
            int time=in.readInt();
            boolean state=in.readBoolean(), block=in.readBoolean();
            // Rebase a synthetic elapsed interval on the real system clock.
            // Retry a poll which straddled a millisecond tick.
            for(int attempt=0;;attempt++){
                if(attempt==100)throw new AssertionError("could not isolate millisecond");
                server.states=server.entities=server.blocks=0;
                long now=Time.millis();
                server.snapshotSyncTime=now-(time-stateAt);
                last.setLong(timer,now-(time-blockAt));
                server.update();
                if(now==Time.millis())break;
            }
            if(server.states!=(state?1:0) || server.entities!=server.states || server.blocks!=(block?1:0)){
                throw new AssertionError("frame "+steps+" Rust="+state+"/"+block+" JAR="+
                    server.states+"/"+server.entities+"/"+server.blocks);
            }
            if(state){states++;stateAt=time;}
            if(block){blocks++;blockAt=time;}
            steps++;
        }
        if(!rust.equals(jar)||!batches.equals(observed))
            throw new AssertionError("health Rust="+rust.size()+" "+observed+" JAR="+jar.size()+" "+batches);
        System.out.println("OK snapshot clock build="+Version.buildString()+" updates="+steps+" health="+jar.size()+
            " batches="+batches+" states="+states+" blocks="+blocks);
    }
    public static void main(String[] args)throws Exception{
        Path root=Path.of(args[0]);
        init(root);
        try(var in=new DataInputStream(Files.newInputStream(root.resolve("cadence.bin")))){
            damage(in);
            updates(in);
        }
    }
}
