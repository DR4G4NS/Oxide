import arc.Core;
import arc.math.Mathf;
import arc.mock.MockApplication;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.GameState;
import mindustry.entities.EntityGroup;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.*;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.UnitPayload;

/** Compare the two stages of dropping a counted passenger after a rule edit.
 * The deferred call runs only after the synchronous notification sequence. */
public final class CheckDropCaps {
    static final class Connection extends Net {
        final List<byte[]> sent = new ArrayList<>();
        Connection(){ super(null); }
        public boolean active(){ return true; }
        public boolean server(){ return true; }
        public boolean client(){ return false; }
        @Override public void send(Object msg,boolean reliable){
            if(!(msg instanceof UnitCapDeathCallPacket || msg instanceof PayloadDroppedCallPacket ||
                msg instanceof UnitDestroyCallPacket))return;
            if(!reliable)throw new AssertionError("unexpected unreliable packet "+msg);
            var p=(Packet)msg;
            var bytes=new ByteArrayOutputStream();
            bytes.write(Net.getPacketId(p));
            p.write(new Writes(new DataOutputStream(bytes)));
            sent.add(bytes.toByteArray());
        }
    }

    @SuppressWarnings("unchecked")
    static void compare(Path dir) throws Exception {
        var queue=new ArrayDeque<Runnable>();
        Core.app=new MockApplication(){
            public void post(Runnable action){queue.addLast(action);}
        };
        var connection=new Connection();
        Vars.net=connection;
        int cases=0, posted=0, failures=0, blocked=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("drop-caps.bin"))))){
            while(in.available()>0){
                int kind=in.readShort();
                Team team=Team.get(in.readUnsignedByte());
                int flags=in.readUnsignedByte(), cap=in.readInt();
                boolean wall=in.readBoolean();
                int id=in.readInt();
                long seed=in.readLong();
                int before=in.readInt();
                boolean added=in.readBoolean(), pending=in.readBoolean();
                int count=in.readInt();
                boolean remains=in.readBoolean();
                int length=in.readUnsignedByte();
                var packets=new ArrayList<byte[]>();
                for(int i=0;i<length;i++)packets.add(in.readNBytes(in.readUnsignedShort()));

                Groups.clear();
                Groups.unit.tree().clear();
                Vars.state=new GameState();
                var rules=Vars.state.rules;
                rules.unitCapVariable=false;
                rules.unitCap=100;
                rules.pvp=(flags&4)!=0;
                var cargo=Vars.content.unit(kind).create(team);
                cargo.spawnedByCore=(flags&8)!=0;
                var oct=Vars.content.unit(24).create(team);
                oct.id=821;
                oct.set(208f,208f);
                oct.rotation=56f;
                int floor=cargo instanceof WaterMovec ? 21 : 33;
                var tile=new Tile(26,26,floor,0,0);
                Vars.world.tiles.set(26,26,tile);
                if(wall)tile.setBlock(Vars.content.block(216),team,0);
                ((Payloadc)oct).payloads().add(new UnitPayload(cargo));
                oct.add();
                Vars.state.teams.updateTeamStats();
                int start=team.data().countType(cargo.type);
                rules.editor=(flags&1)!=0;
                rules.disableUnitCap=(flags&2)!=0;
                rules.unitCap=cap;
                EntityGroup.checkNextId(id-1);
                connection.sent.clear();
                queue.clear();
                Mathf.rand.setSeed(seed);
                Call.payloadDropped(oct,208f,208f);
                boolean released=cargo.isAdded(), rejected=cargo.dead;
                if(!released)blocked++;
                if(rejected)posted++;
                if(released && cargo.id!=id)throw new AssertionError("unmatched entity id "+cargo.id+" expected "+id);
                int after=team.data().countType(cargo.type);
                while(!queue.isEmpty())queue.removeFirst().run();
                boolean same=packets.size()==connection.sent.size();
                for(int i=0;same && i<length;i++)same=Arrays.equals(packets.get(i),connection.sent.get(i));
                if(before!=start || added!=released || pending!=rejected || count!=after || remains!=cargo.isAdded() || !same){
                    if(++failures<=10)System.err.printf("kind=%d team=%d cap=%d flags=%d wall=%s Rust/JAR before=%d/%d added=%s/%s rejected=%s/%s count=%d/%d remains=%s/%s frames=%d/%d same=%s%n",
                        kind,team.id,cap,flags,wall,before,start,added,released,pending,rejected,count,after,remains,cargo.isAdded(),length,connection.sent.size(),same);
                }
                cases++;
            }
        }
        if(cases!=192 || failures!=0 || posted!=23 || blocked!=9)
            throw new AssertionError("drops="+cases+" posted="+posted+" blocked="+blocked+" failures="+failures);
        System.out.println("OK passenger caps cases="+cases+" posted="+posted+" blocked="+blocked);
    }
}
