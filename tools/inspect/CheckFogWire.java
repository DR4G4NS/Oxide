import arc.struct.Bits;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.UnitTypes;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.net.*;

/** Hand the exact Rust packets to the generated client code and track disappearing actors. */
public final class CheckFogWire {
    static int frames, hidden, reveals, shooting, loaded;
    static Set<Integer> old = new HashSet<>();

    static void init(Path dir) throws Exception {
        Version.init();
        CheckWorldSave.setup(dir);
        Vars.world.resize(144,144).fill();
        Groups.resize(-250,-250,1652,1652);
        Vars.fogControl=new FogControl();
        Vars.netClient=new NetClient();
        Vars.net.setClientConnected();
        Vars.state.rules.unitCap=2000;
        Vars.state.set(GameState.State.playing);
        Vars.state.rules.fog=Vars.state.rules.pvp=Vars.state.rules.staticFog=true;
        Vars.state.rules.waves=false;
        // Leave the background worker stopped. Put a single stationary Dagger's
        // disk in the read buffer using the version's own rasterizer.
        var data=new ByteArrayOutputStream();
        var out=new DataOutputStream(data);
        out.writeByte(1);
        out.writeShort(144);
        out.writeShort(144);
        out.writeByte(Team.sharded.id);
        for(int left=144*144;left>0;left-=127)out.writeByte(Math.min(left,127));
        Vars.fogControl.read(new DataInputStream(new ByteArrayInputStream(data.toByteArray())));
        var get=FogControl.class.getDeclaredMethod("data",Team.class);
        get.setAccessible(true);
        var team=get.invoke(Vars.fogControl,Team.sharded);
        var buffer=team.getClass().getDeclaredField("read");
        buffer.setAccessible(true);
        var circle=FogControl.class.getDeclaredMethod("circle",Bits.class,int.class,int.class,int.class);
        circle.setAccessible(true);
        circle.invoke(null,buffer.get(team),60,60,(int)UnitTypes.dagger.fogRadius);
    }

    static void step(DataInputStream in,int tick)throws Exception{
        var units=new TreeMap<Integer,Unit>();
        var concealed=new TreeSet<Integer>();
        for(int i=0;i<4;i++){
            int id=in.readInt(), kind=in.readShort();
            var type=kind<0?UnitTypes.alpha:Vars.content.unit(kind);
            var u=type.create(Team.get(in.readUnsignedByte()));
            u.set(in.readFloat(),in.readFloat());
            u.isShooting=in.readBoolean();
            units.put(id,u);
            if(u.isSyncHidden(Team.sharded))concealed.add(id);
            if(u.isShooting && u.inFogTo(Team.sharded))shooting++;
        }
        var wanted=new TreeSet<Integer>();
        for(var e:units.entrySet()){
            if(!e.getValue().inFogTo(Team.sharded))wanted.add(e.getKey());
        }
        var world=new DataInputStream(new ByteArrayInputStream(in.readNBytes(in.readInt())));
        int size=world.readInt();
        if(size!=wanted.size())throw new AssertionError("world "+tick+" size="+size+" expected="+wanted);
        for(int i=0;i<size;i++){
            var chunk=new DataInputStream(new ByteArrayInputStream(world.readNBytes(world.readInt())));
            var u=(Unit)EntityMapping.map(chunk.readUnsignedByte()).get();
            int id=chunk.readInt();
            u.id=id;
            u.read(Reads.get(chunk));
            if(!wanted.remove(id) || chunk.available()!=0 || u.team!=units.get(id).team || u.type!=units.get(id).type)
                throw new AssertionError("world actor "+id+" tick="+tick);
            loaded++;
        }
        if(!wanted.isEmpty() || world.available()!=0)throw new AssertionError("world mismatch tick="+tick);
        var removed=new TreeSet<Integer>();
        var synced=new TreeSet<Integer>();
        int count=in.readUnsignedByte();
        for(int i=0;i<count;i++){
            byte id=in.readByte();
            int len=in.readUnsignedShort();
            var frame=in.readNBytes(len);
            var bytes=new ByteArrayInputStream(frame);
            Packet p=Net.newPacket(id);
            p.read(new Reads(new DataInputStream(bytes)),len);
            p.handled();
            var out=new ByteArrayOutputStream();
            p.write(new Writes(new DataOutputStream(out)));
            if(bytes.available()!=0 || !Arrays.equals(frame,out.toByteArray()))
                throw new AssertionError("packet "+id+" did not round trip");
            if(p instanceof HiddenSnapshotCallPacket h){
                for(int j=0;j<h.ids.size;j++){
                    if(!removed.add(h.ids.get(j)))throw new AssertionError("duplicate hidden ID");
                }
            }else if(p instanceof EntitySnapshotCallPacket e){
                var input=new DataInputStream(new ByteArrayInputStream(e.data));
                var read=new Reads(input);
                for(int j=0;j<e.amount;j++){
                    int actor=input.readInt();
                    if(!synced.add(actor))throw new AssertionError("duplicate actor "+actor);
                    var entity=(Syncc)EntityMapping.map(input.readUnsignedByte()).get();
                    entity.id(actor);
                    entity.readSync(read);
                    if(entity instanceof Unit u){
                        Unit ref=units.get(actor);
                        if(ref==null || ref.type!=u.type || ref.team!=u.team || ref.isShooting!=u.isShooting)
                            throw new AssertionError("wrong actor state "+actor+" tick="+tick+" type="+u.type);
                    }
                }
                if(input.available()!=0)throw new AssertionError("trailing sync bytes");
            }else throw new AssertionError("unexpected packet "+p);
            p.handleClient();
            frames++;
        }
        var expected=new TreeSet<>(units.keySet());
        expected.removeAll(concealed);
        expected.add(1_000_002);
        if(!removed.equals(concealed) || !synced.equals(expected))
            throw new AssertionError("tick "+tick+" hidden="+removed+"/"+concealed+" visible="+synced+"/"+expected);
        for(int actor:units.keySet()){
            boolean present=Groups.sync.getByID(actor)!=null;
            if(present!=expected.contains(actor))
                throw new AssertionError("client presence "+present+" actor "+actor+" tick "+tick);
            if(present && old.contains(actor))reveals++;
        }
        if(Groups.player.getByID(1_000_002)==null)throw new AssertionError("lost player");
        old=concealed;
        hidden+=removed.size();
    }

    public static void main(String[] args)throws Exception{
        init(Path.of(args[0]));
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"fog-wire.bin"))))){
            for(int t=0;t<180;t++)step(in,t);
            if(in.read()!=-1)throw new AssertionError("trailing ticks");
        }
        CheckSyncOrder.hidden(Path.of(args[0]));
        CheckReplication.check(Path.of(args[0]));
        if(reveals<12 || shooting<24)throw new AssertionError("missing cycles");
        System.out.printf("OK fog network build=%s ticks=180 packets=%d hidden=%d returns=%d firing=%d worlds=180 loaded=%d%n",
            Version.buildString(),frames,hidden,reveals,shooting,loaded);
    }
}
