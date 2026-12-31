import arc.struct.Seq;
import arc.util.Log;
import arc.util.io.Writes;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.*;
import mindustry.core.NetServer;
import mindustry.core.Version;
import mindustry.gen.InfoMessageCallPacket;
import mindustry.gen.Player;
import mindustry.net.*;
import mindustry.net.Administration.Config;
import mindustry.net.Packets.*;
import static mindustry.Vars.*;

/** ConnectPacket handler through its final decision before sendWorldData. */
public final class CheckJoinPolicy {
    static int cases, welcomes, notices, custom, records;
    static final class Peer extends NetConnection {
        KickReason reason;
        boolean streamed;
        InfoMessageCallPacket notice;
        Peer(){super("127.0.0.1");}
        public void close(){}
        public void send(Object o,boolean reliable){
            if(o instanceof InfoMessageCallPacket info && reliable && notice==null && reason==null){
                notice=info;
                notices++;
            }else throw new AssertionError("unexpected "+o);
        }
        public void kick(KickReason why,long duration){
            if(reason!=null || duration!=0)throw new AssertionError("unexpected kick duration "+duration);
            reason=why;
        }
    }
    static void init(Path dir)throws Exception{
        CheckRoundState.init(dir);
        mods=new mindustry.mod.Mods();
        net=new Net(null){
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public Iterable<NetConnection> getConnections(){return List.of();}
        };
        netServer=new NetServer(){
            public void sendWorldData(Player p){((Peer)p.con).streamed=true;}
        };
        Log.level=Log.LogLevel.err;
        Config.uuidChangeLimit.set(0);
    }
    static byte[] payload(Packet p){
        var b=new ByteArrayOutputStream();
        p.write(new Writes(new DataOutputStream(b)));
        return b.toByteArray();
    }
    static void trial(DataInputStream in)throws Exception{
        var c=new Peer();
        var p=new ConnectPacket();
        p.uuid="trial-"+cases;
        p.usid="device";
        p.version=in.readInt();
        p.versionType=in.readBoolean()?in.readUTF():null;
        p.name=in.readUTF();
        p.locale="es";
        p.mods=new Seq<>();
        Config.allowCustomClients.set(in.readBoolean());
        int membership=in.readUnsignedByte();
        Config.whitelist.set(membership!=0);
        var record=netServer.admins.getInfo(p.uuid);
        if(membership==2){
            record.adminUsid=p.usid;
            netServer.admins.whitelist(p.uuid);
        }
        net.handleServerReceived(c,p);
        CheckRoundState.context=p.uuid+" "+p.version+" "+p.versionType;
        int expected=in.readByte();
        CheckRoundState.eq("reason",expected,c.reason==null?-1:c.reason.ordinal());
        CheckRoundState.eq("stream",expected==-1,c.streamed);
        CheckRoundState.eq("client",in.readBoolean(),c.modclient);
        CheckRoundState.eq("joined",in.readInt(),record.timesJoined);
        CheckRoundState.eq("notice",in.readBoolean(),c.notice!=null);
        if(c.notice!=null){
            var buf=ByteBuffer.wrap(in.readNBytes(in.readUnsignedShort()));
            var saved=net;
            net=CheckRoundState.recipient;
            var actual=(InfoMessageCallPacket)CheckRoundState.codec.read(buf);
            actual.handled();
            net=saved;
            if(buf.hasRemaining() || !Arrays.equals(payload(c.notice),payload(actual)))
                throw new AssertionError("different whitelist notice");
        }
        if(c.streamed)welcomes++;
        if(c.modclient)custom++;
        records+=record.timesJoined;
        cases++;
    }
    // Fixtures omit identity mappings. Check every changed key and, on
    // the reference JVM, every unchanged one. Newer JDKs add case pairs.
    static void casePairs(Path dir)throws Exception{
        try(var in = new DataInputStream(Files.newInputStream(dir.resolve("case-pairs.bin")))){
            int next = in.readInt(), changes = 0;
            for(int code = 0; code <= Character.MAX_CODE_POINT; code++){
                if(code >= 0xd800 && code <= 0xdfff) continue;
                int folded = code;
                if(code == next){
                    folded = in.readInt();
                    if(!Character.toString(code).equalsIgnoreCase(Character.toString(folded)))
                        throw new AssertionError("case mismatch at " + code);
                    changes++;
                    next = in.available() == 0 ? -1 : in.readInt();
                }
                if(Runtime.version().feature() == 17 &&
                    Character.toLowerCase(Character.toUpperCase(code)) != folded)
                    throw new AssertionError("unexpected name key at " + code);
            }
            CheckRoundState.eq("end of case pairs", -1, next);
            CheckRoundState.eq("changed keys", 1416, changes);
        }
    }

    static void names(Path dir)throws Exception{
        headless = true;
        Config.whitelist.set(false);
        Config.allowCustomClients.set(false);
        int conflicts = 0;
        try(var in = new DataInputStream(Files.newInputStream(dir.resolve("login-names.bin")))){
            for(int i = 1; i <= 108; i++){
                mindustry.gen.Groups.player.clear();
                var existing = Player.create();
                existing.name = in.readUTF();
                existing.con = new Peer();
                existing.con.uuid = "present-" + i;
                existing.con.usid = "present-device";
                mindustry.gen.Groups.player.add(existing);
                netServer.admins.updatePlayerJoined(existing.uuid(), "192.0.2.1", existing.name);
                var record = netServer.admins.getInfo(existing.uuid());
                var p = new ConnectPacket();
                p.uuid = "joining-" + i;
                p.usid = "joining-device";
                p.version = Version.build;
                p.versionType = "official";
                p.locale = "es";
                p.name = in.readUTF();
                p.mods = new Seq<>();
                Config.strict.set(in.readBoolean());
                CheckRoundState.context = "names " + i + " " + existing.name + " vs " + p.name;
                CheckRoundState.eq("history", in.readBoolean(), netServer.admins.findByName(p.name).contains(record));
                CheckRoundState.eq("admin lookup", in.readBoolean(),
                    existing.plainName().equalsIgnoreCase(arc.util.Strings.stripColors(p.name)));
                var peer = new Peer();
                net.handleServerReceived(peer, p);
                boolean duplicate = in.readBoolean();
                CheckRoundState.eq("connection", duplicate ? KickReason.nameInUse : null, peer.reason);
                CheckRoundState.eq("stream", !duplicate, peer.streamed);
                if(duplicate) conflicts++;
            }
            CheckRoundState.eq("end of names", -1, in.read());
        }
        CheckRoundState.eq("duplicates", 36, conflicts);
        System.out.println("OK names=108 duplicates=" + conflicts);
    }

    public static void main(String[] args)throws Exception{
        Path folder=Path.of(args[0]);
        init(folder);
        try(var in=new DataInputStream(Files.newInputStream(folder.resolve("admission.bin")))){
            while(in.available()>0)trial(in);
        }
        casePairs(folder);
        names(folder);
        System.out.println("OK admission build="+Version.buildString()+" cases="+cases+" streams="+welcomes+
            " notices="+notices+" custom="+custom+" joins="+records);
    }
}
