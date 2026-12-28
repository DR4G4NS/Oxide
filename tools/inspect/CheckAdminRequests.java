import arc.util.*;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.*;

/** Replay actual client RPCs. Observe their immediate effects without advancing
 * the clock between two requests, including on a paused dedicated server. */
public final class CheckAdminRequests {
    static int count,skips,kicks,traces,transfers;
    static String context;

    static final class Peer extends NetConnection {
        byte[] reply = {};
        boolean closed;
        Peer(int number,boolean operator){
            super("10.2."+count+"."+number);
            uuid="peer-"+count+"-"+number;
            mobile=number==1;
            hasConnected=true;
            player=Player.create();
            player.id=1000000+number;
            player.con=this;
            player.team(Team.sharded);
            player.locale="es";
            player.name="Pilot "+number;
            player.admin=operator;
            player.add();
            Vars.netServer.admins.updatePlayerJoined(uuid,address,player.name);
        }
        public void close(){closed=true;}
        public void send(Object packet,boolean reliable){
            if(!reliable || reply.length!=0)throw new AssertionError(context+" repeated or unreliable "+packet);
            if(packet instanceof TraceInfoCallPacket)traces++;
            else if(packet instanceof KickCallPacket2)kicks++;
            else throw new AssertionError(context+" unexpected "+packet);
            var raw=new ByteArrayOutputStream();
            var out=new Writes(new DataOutputStream(raw));
            out.b(Vars.net.getPacketId((Packet)packet));
            ((Packet)packet).write(out);
            reply=raw.toByteArray();
        }
        void verify(DataInputStream in)throws Exception{
            var history=Vars.netServer.admins;
            if(player.team()!=Team.sharded)transfers++;
            eq("team",in.readUnsignedByte(),(int)player.team().id);
            eq("ID ban",in.readBoolean(),history.isIDBanned(uuid));
            eq("IP ban",in.readBoolean(),history.isIPBanned(address));
            eq("kick count",in.readInt(),history.getInfo(uuid).timesKicked);
            eq("cooldown",in.readBoolean(),history.getKickTime(uuid,address)>Time.millis());
            eq("closed",closed,kicked);
            var rust=in.readNBytes(in.readUnsignedShort());
            if(!Arrays.equals(rust,reply))
                throw new AssertionError(context+" address="+address+" reply "+Arrays.mismatch(rust,reply)+
                    " Rust="+Arrays.toString(rust)+" JAR="+Arrays.toString(reply));
        }
    }

    static void eq(String name,Object rust,Object jar){
        if(!Objects.equals(rust,jar))throw new AssertionError(context+" "+name+" Rust="+rust+" JAR="+jar);
    }
    static void run(DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        int role=in.readUnsignedByte(), mode=in.readUnsignedByte();
        var actor=new Peer(1,role>=4);
        var target=new Peer(2,role%4==2);
        var state=Vars.state;
        state.wave=19;
        state.wavetime=177.25f;
        state.stats.wavesLasted=7;
        state.enemies=1;
        state.rules.waveSpacing=333.5f;
        state.rules.waves=(mode&2)!=0;
        state.rules.waveTimer=(mode&4)!=0;
        state.rules.waitEnemies=(mode&8)!=0;
        state.set((mode&1)!=0?GameState.State.paused:GameState.State.playing);
        var bytes=in.readNBytes(in.readUnsignedShort());
        var call=new AdminRequestCallPacket();
        call.read(new Reads(new DataInputStream(new ByteArrayInputStream(bytes))),bytes.length);
        call.handled();
        context="case="+count+" role="+role+" action="+call.action+" params="+call.params+" mode="+mode;
        var expected=switch(role%4){case 0->actor.player;case 3->null;default->target.player;};
        eq("other",expected,call.other);
        call.handleServer(actor);
        if(call.action==Packets.AdminAction.wave)call.handleServer(actor);
        eq("wave",in.readInt(),state.wave);
        eq("time",in.readFloat(),state.wavetime);
        eq("wavesLasted",in.readInt(),state.stats.wavesLasted);
        skips+=state.wave-19;
        actor.verify(in);
        target.verify(in);
        count++;
    }
    public static void main(String[] args)throws Exception{
        var root=Path.of(args[0]);
        CheckRoundState.init(root);
        Vars.state.rules.spawns.clear();
        Log.level=Log.LogLevel.err;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(root.resolve("actions.bin"))))){
            while(in.available()>0)run(in);
        }
        System.out.println("OK admin actions build="+Version.buildString()+" cases="+count+
            " skips="+skips+" kicks="+kicks+" traces="+traces+" transfers="+transfers);
    }
}
