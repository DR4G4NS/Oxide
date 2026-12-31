import arc.util.Log;
import arc.util.io.Writes;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.*;
import mindustry.net.Administration.Config;

/** Observe NetServer notifications separately from respawn and teardown RPCs. */
public final class CheckPresence {
    record Message(boolean personal, byte[] payload) {}
    static final List<Message> calls=new ArrayList<>();
    static final ArcNetProvider.PacketSerializer serializer = new ArcNetProvider.PacketSerializer();
    static int cases, notices, greetings;
    static boolean reading;

    static byte[] payload(Packet packet) {
        var data=new ByteArrayOutputStream();
        var out=new Writes(new DataOutputStream(data));
        out.b(Vars.net.getPacketId(packet));
        packet.write(out);
        return data.toByteArray();
    }
    static void record(Object packet,boolean reliable,boolean personal){
        if(packet instanceof SendMessageCallPacket || packet instanceof SendMessageCallPacket2){
            if(!reliable)throw new AssertionError("unreliable message");
            calls.add(new Message(personal,payload((Packet)packet)));
            if(personal)greetings++; else notices++;
        }
    }
    static final class Peer extends NetConnection {
        Peer(String name){
            super("127.0.0.1");
            uuid="traveller";
            player=Player.create();
            player.id=1000042;
            player.name=name;
            player.con=this;
            player.team(Team.sharded);
            player.locale="es";
        }
        public void close(){}
        public void send(Object packet,boolean reliable){record(packet,reliable,true);}
    }
    static void trial(DataInputStream in)throws Exception{
        Groups.clear();
        calls.clear();
        boolean joined=in.readBoolean(), entering=in.readBoolean(), leaving=in.readBoolean();
        var peer=new Peer(in.readUTF());
        Config.showConnectMessages.set(entering);
        Config.motd.set(in.readUTF());
        if(joined)for(int i=0;i<3;i++)NetServer.connectConfirm(peer.player);
        Config.showConnectMessages.set(leaving);
        NetServer.onDisconnect(peer.player,"closed");
        NetServer.onDisconnect(peer.player,"closed");
        if(in.readUnsignedByte()!=calls.size()) throw new AssertionError("case "+cases+" messages "+calls);
        for(var event:calls){
            boolean personal=in.readBoolean();
            var frame=ByteBuffer.wrap(in.readNBytes(in.readUnsignedShort()));
            reading=true;
            var message=(Packet)serializer.read(frame);
            reading=false;
            message.handled();
            if(frame.hasRemaining() || personal!=event.personal || !Arrays.equals(payload(message),event.payload))
                throw new AssertionError("case "+cases+" message "+message);
        }
        cases++;
    }
    public static void main(String[] args)throws Exception{
        Path root=Path.of(args[0]);
        CheckRoundState.init(root);
        Log.level=Log.LogLevel.err;
        Vars.net=new Net(null){
            public boolean active(){return true;}
            public boolean server(){return !reading;}
            public boolean client(){return reading;}
            public void send(Object packet,boolean reliable){record(packet,reliable,false);}
        };
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(root.resolve("presence.bin"))))){
            while(in.available()>0)trial(in);
        }
        System.out.println("OK presence build="+Version.buildString()+" cases="+cases+
            " public="+notices+" private="+greetings);
    }
}
