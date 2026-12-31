import arc.util.Time;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.core.NetClient;
import mindustry.gen.*;
import mindustry.net.Net;

/** Compare the server's output between scheduled snapshots, then replay it
 * on a client that missed all later inventory changes. */
final class CheckDeathTraffic {
    static final int first=3100000, count=64;

    static final class Wire extends Net {
        boolean receiving;
        int deaths, extra;
        final ByteArrayOutputStream records=new ByteArrayOutputStream();

        Wire(){super(null);}
        public boolean active(){return true;}
        public boolean server(){return !receiving;}
        public boolean client(){return receiving;}
        public void send(Object value, boolean reliable){
            if(value instanceof UnitDeathCallPacket death){
                if(!reliable || receiving)throw new AssertionError("unexpected transport");
                records.write(Net.getPacketId(death));
                death.write(new Writes(new DataOutputStream(records)));
                deaths++;
            }else if(value instanceof EntitySnapshotCallPacket){
                extra++;
            }
        }
    }

    static void restore(byte[] snapshots)throws IOException{
        var input=new DataInputStream(new ByteArrayInputStream(snapshots));
        while(input.available()>0){
            int amount=input.readUnsignedShort();
            int size=input.readUnsignedShort();
            int start=input.available();
            for(int n=0;n<amount;n++)NetClient.readSyncEntity(input,Reads.get(input));
            if(start-input.available()!=size)throw new AssertionError("snapshot size");
        }
        if(Groups.unit.size()!=count)throw new AssertionError("missing sync bodies "+Groups.unit.size());
        for(int i=0;i<count;i++){
            var u=Groups.unit.getByID(first+i);
            int item=new int[]{0,7,3,14}[i/8%4];
            int amount=new int[]{0,0,5,3}[i/8%4];
            if(u==null || u.stack.item==null || u.stack.item.id!=item || u.stack.amount!=amount)
                throw new AssertionError("missing initial stack "+i);
        }
    }

    static void run(Path dir)throws IOException{
        Vars.netClient=new NetClient();
        Vars.state.rules.damageExplosions=false;
        Vars.state.rules.unitCap=1000;
        int batches=0,removed=0,pending=0;
        var link=new Wire();
        Vars.net=link;
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("death-traffic.bin")))){
            for(int mode=0;mode<2;mode++){
                Groups.clear();
                Time.clear();
                link.receiving=false;
                link.records.reset();
                Vars.state.rules.fog=mode==1;
                if(in.readBoolean()!=Vars.state.rules.fog)throw new AssertionError("fog");
                var bytes=new ByteArrayOutputStream();
                var out=new DataOutputStream(bytes);
                int groups=in.readInt();
                if(groups<2)throw new AssertionError("missing batches");
                batches+=groups;
                for(int i=0;i<groups;i++){
                    int amount=in.readUnsignedShort(),length=in.readUnsignedShort();
                    out.writeShort(amount);
                    out.writeShort(length);
                    out.write(in.readNBytes(length));
                }
                for(int i=0;i<count;i++)Vars.netClient.clearRemovedEntity(first+i);
                restore(bytes.toByteArray());
                for(int i=0;i<count;i++){
                    var u=Groups.unit.getByID(first+i*17%count);
                    if(i%3==0)u.stack.set(Vars.content.item(1),1);
                    u.kill();
                    u.kill();
                }
                var frames=in.readNBytes(count*5);
                if(!Arrays.equals(frames,link.records.toByteArray()) || link.extra!=0)
                    throw new AssertionError("death traffic deaths="+link.deaths+" extra="+link.extra);

                // A late UDP copy of the initial snapshot must not revive a
                // dead ground unit, even if a death arrived before its body.
                Groups.clear();
                Time.clear();
                link.receiving=true;
                for(int i=0;i<count;i++)Vars.netClient.clearRemovedEntity(first+i);
                restore(bytes.toByteArray());
                var raw=new DataInputStream(new ByteArrayInputStream(frames));
                for(int i=0;i<count;i++){
                    var p=new UnitDeathCallPacket();
                    if(raw.readUnsignedByte()!=(Net.getPacketId(p)&255))throw new AssertionError("id");
                    p.read(Reads.get(raw),4);
                    p.handled();
                    var u=Groups.unit.getByID(p.uid);
                    if(u==null)throw new AssertionError("wrong target "+p.uid);
                    if(i==0){
                        u.remove();
                        Vars.netClient.clearRemovedEntity(p.uid);
                    }
                    p.handleClient();
                    if(!Vars.netClient.isEntityUsed(p.uid))throw new AssertionError("untracked removal "+p.uid);
                    if(u.isAdded()){
                        if(!u.dead || !u.type.createWreck || !u.type.flying)throw new AssertionError("live "+u);
                        pending++;
                    }else removed++;
                }
                int left=Groups.unit.size();
                var replay=new DataInputStream(new ByteArrayInputStream(bytes.toByteArray()));
                for(int i=0;i<groups;i++){
                    short amount=replay.readShort();
                    NetClient.entitySnapshot(amount,replay.readNBytes(replay.readUnsignedShort()));
                }
                if(Groups.unit.size()!=left)throw new AssertionError("late sync revived a removed unit");
            }
            if(in.read()!=-1)throw new AssertionError("trailing death data");
        }
        if(removed!=48 || pending!=80 || link.deaths!=128)throw new AssertionError("coverage "+removed+"/"+pending);
        System.out.println("OK death traffic snapshots="+batches+" deaths="+link.deaths+
            " extra="+link.extra+" removed="+removed+" falling="+pending);
    }
}
