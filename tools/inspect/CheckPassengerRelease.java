import arc.math.Mathf;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.UnitTypes;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.blocks.payloads.UnitPayload;

/** Observe Tile.preChanged while the outgoing building is still solid. */
final class CheckPassengerRelease {
    static final class Wire extends Net{
        final ByteArrayOutputStream bytes=new ByteArrayOutputStream();
        Wire(){super(null);}
        public boolean active(){return true;}
        public boolean server(){return true;}
        public boolean client(){return false;}
        public void send(Object p,boolean reliable){
            if(!(p instanceof UnitSpawnCallPacket spawn))return;
            if(reliable || bytes.size()!=0)throw new AssertionError("repeated release");
            bytes.write(Net.getPacketId(spawn));
            spawn.write(Writes.get(new DataOutputStream(bytes)));
        }
    }
    static final int[] released=new int[7];
    static final Map<Integer,Integer> byHost=new TreeMap<>();
    static int count,random,admissions,records;
    static void trial(DataInputStream in)throws Exception{
        int host=in.readShort(),kind=in.readShort(),mode=in.readUnsignedByte(),id=in.readInt();
        boolean expected=in.readBoolean();
        long next=in.readLong();
        byte[] packet=in.readNBytes(in.readUnsignedShort());
        Vars.net=new Net(null);
        CheckFieldTurns.ocean();
        Vars.state.rules.unitCapVariable=false;
        Vars.state.rules.unitCap=mode==2?0:8;
        Vars.state.rules.unitPayloadsExplode=mode==1;
        var type=Vars.content.unit(kind);
        if(mode==3)Vars.state.rules.bannedUnits.add(type);
        var site=Vars.world.tile(18,15);
        site.setBlock(Vars.content.block(host),Team.sharded,0);
        var b=site.build;
        var unit=type.create(Team.sharded);
        unit.id(id);
        unit.vel.set(1.25f,-.75f);
        var cargo=new UnitPayload(unit);
        cargo.set(b.x-(mode==4?32:0),b.y,0);
        b.handlePayload(b,cargo);
        if(mode==5){
            var other=UnitTypes.dagger.create(Team.crux);
            other.set(unit);
            other.add();
        }
        if(mode==6){
            b.update();
            if(b.getPayload()!=null)throw new AssertionError("lost work slot");
        }
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        var wire=new Wire();
        Vars.net=wire;
        Mathf.rand.setSeed(123450+mode);
        if(mode==1 || mode==2 || mode==6)b.kill();
        else site.remove();
        boolean live=unit.isAdded();
        if(live!=(wire.bytes.size()>0) || site.build!=null)throw new AssertionError("missing notice or removal");
        if(live){
            released[mode]++;
            byHost.merge(host,1,Integer::sum);
        }
        if(live!=expected)admissions++;
        if(next!=CheckPayloadDump.peek())random++;
        int offset=Arrays.mismatch(packet,wire.bytes.toByteArray());
        if(offset>=0 && records++<10)
            System.err.println("host="+host+" unit="+kind+" mode="+mode+" offset="+offset+
                    " live="+expected+"/"+live+" position="+unit.x+","+unit.y);
        count++;
    }
    public static void main(String[] args)throws Exception{
        CheckAirPower.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"lost-passengers.bin"))))){
            while(in.available()>0)trial(in);
        }
        System.out.println("OK passenger release build="+Version.buildString()+" cases="+count+
            " released="+Arrays.toString(released)+" holders="+byHost);
        if(count!=370 || !Arrays.equals(released,new int[]{48,48,0,0,60,36,0}) || admissions+random+records!=0)
            throw new AssertionError("admissions="+admissions+" next="+random+" packets="+records);
    }
}
