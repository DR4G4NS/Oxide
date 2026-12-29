import arc.Core;
import arc.net.ArcNet;
import arc.net.Server;
import arc.struct.StringMap;
import java.io.*;
import java.net.*;
import java.nio.ByteBuffer;
import java.nio.channels.DatagramChannel;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.core.NetServer;
import mindustry.core.Version;
import mindustry.game.Gamemode;
import mindustry.game.Rules;
import mindustry.net.Administration.Config;
import mindustry.net.ArcNetProvider;
import mindustry.net.NetworkIO;

/** NetworkIO advertises the same server through two different ArcNet
 * responders. Send both requests to loopback on ephemeral ports. */
public final class CheckDiscovery {
    static int cases, cuts;
    static final int[] ports={7123,1,6567,32767,32768,49153,65535};
    static final int[] widths={100,64,32,100,50};

    static String value(int slot,int test){
        if(test==0)return new String[]{"Oxide","maze","official","off",""}[slot];
        int extra=(test-1)%6;
        return "x".repeat(widths[slot]-extra)+"🌋☃";
    }

    static ByteBuffer listing(int test,Gamemode mode){
        Config.serverName.set(value(0,test));
        Vars.state.map=new mindustry.maps.Map(null,32,32,StringMap.of("name",value(1,test)),false,1);
        Version.type=value(2,test);
        Config.desc.set(value(3,test));
        Vars.state.rules=mode.apply(new Rules());
        Vars.state.rules.modeName=test==0?null:value(4,test);
        Vars.state.wave=123;
        Core.settings.put("totalPlayers",7);
        Core.settings.put("port",ports[test]);
        return NetworkIO.writeServerData().flip();
    }

    static void compare(DataInputStream in,int test,Gamemode mode)throws Exception{
        ByteBuffer official=listing(test,mode);
        int len=official.remaining();
        byte[] udp=in.readNBytes(in.readUnsignedShort());
        byte[] lan=in.readNBytes(in.readUnsignedShort());
        int mismatch=Arrays.mismatch(Arrays.copyOf(official.array(),len),udp);
        if(mismatch!=-1 || !Arrays.equals(official.array(),lan))
            throw new AssertionError("discovery "+mode+" case="+test+" byte="+mismatch+" lengths="+len+"/"+udp.length+"/"+lan.length);
        var host=NetworkIO.readServerData(0,"127.0.0.1",official);
        if(official.hasRemaining() || host.mode!=mode || host.players!=7 || host.wave!=123 ||
           host.port!=(short)ports[test] || host.playerLimit!=20 || (test==0 && (host.modeName!=null || !host.description.isEmpty())))
            throw new AssertionError("decoded listing "+mode);
        if(host.mapname.endsWith("\ufffd"))cuts++;
        cases++;
    }

    static int transport()throws Exception{
        boolean limited=!Version.buildString().equals("160.5");
        int replies=0;
        var local=new InetSocketAddress("127.0.0.1",0);
        var provider=new ArcNetProvider();
        var server=(Server)CheckRegistry.field(provider,"server");
        var errors=new java.util.concurrent.ConcurrentLinkedQueue<Throwable>();
        ArcNet.errorHandler=errors::add;
        try(var udp=new DatagramSocket(local)){
            int port;
            try(var selection=new DatagramSocket(local)){port=selection.getLocalPort();}
            server.setMulticast("227.2.7.7",port);
            server.bind(local,local);
            var direct=(DatagramChannel)CheckRegistry.field(CheckRegistry.field(server,"udp"),"datagramChannel");
            var receiver=CheckRegistry.field(server,"discoveryReceiver");
            // Wait for the receiver thread to bind. No packet goes to a LAN peer.
            for(int i=0;i<300 && CheckRegistry.field(receiver,"socket")==null && errors.isEmpty();i++)Thread.sleep(10);
            if(!errors.isEmpty())throw new AssertionError("multicast startup "+errors);
            var expected=listing(0,Gamemode.survival);
            var query=ByteBuffer.allocate(16);
            CheckRegistry.codec.write(query,new arc.net.FrameworkMessage.DiscoverHost());
            for(int i=0;i<6;i++){
                boolean lan=i%2==1;
                SocketAddress to=lan?new InetSocketAddress("127.0.0.1",port):direct.getLocalAddress();
                udp.send(new DatagramPacket(query.array(),query.position(),to));
                if(!lan)for(int n=0;n<4;n++)server.update(3);
                var reply=new DatagramPacket(new byte[1024],1024);
                boolean denied=limited && i==5;
                udp.setSoTimeout(denied?200:3000);
                try{udp.receive(reply);}catch(SocketTimeoutException e){
                    if(denied)break;
                    throw e;
                }
                int length=lan?expected.capacity():expected.limit();
                if(denied || reply.getLength()!=length || !Arrays.equals(reply.getData(),0,length,expected.array(),0,length))
                    throw new AssertionError("responder "+i+" got "+reply.getLength()+" expected "+length);
                replies++;
            }
        }finally{server.close();provider.dispose();}
        return replies;
    }

    static int reopened() throws Exception {
        var local=new InetSocketAddress("127.0.0.1",0);
        var provider=new ArcNetProvider();
        var server=(Server)CheckRegistry.field(provider,"server");
        int[] replies={0};
        try {
            // The same provider survives stop/host. Call its registered
            // handler directly to avoid counting receiver thread startup.
            server.setMulticast("227.2.7.7",0);
            for(int phase=0;phase<2;phase++){
                server.bind(local,local);
                var handler=(arc.net.ServerDiscoveryHandler)CheckRegistry.field(server,"discoveryHandler");
                for(int i=0;i<3;i++) handler.onDiscoverReceived(local.getAddress(), buffer -> replies[0]++);
                server.close();
            }
        } finally {server.close();provider.dispose();}
        return replies[0];
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(32,32);
        Vars.netServer=new NetServer();
        Vars.netServer.admins.setPlayerLimit(20);
        try(var in=new DataInputStream(Files.newInputStream(Path.of(args[0],"discovery.bin")))){
            for(Gamemode mode:Gamemode.all)for(int i=0;i<7;i++)compare(in,i,mode);
            if(in.read()!=-1)throw new AssertionError("trailing listings");
        }
        int replies=transport();
        int after=reopened();
        if(after!=replies) throw new AssertionError("discovery after rebind "+after+" versus "+replies);
        System.out.println("OK discovery build="+Version.buildString()+" listings="+cases+" cutMaps="+cuts+" datagrams="+replies+" rebound="+after);
    }
}
