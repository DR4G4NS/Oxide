import arc.Core;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.blocks.defense.Door.DoorBuild;
import mindustry.world.blocks.payloads.UnitPayload;

/** Run the official dump predicate through the last client guard. Inserting
 * neighbours into the unit quadtree exercises the actual hitbox intersection. */
public final class CheckPayloadDump {
    static void init() {
        Vars.headless = true;
        Core.app = new arc.mock.MockApplication();
        Core.settings = new arc.Settings();
        Core.audio = new arc.mock.MockAudio();
        Core.camera = new arc.graphics.Camera();
        Core.graphics = new arc.mock.MockGraphics();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new GameState();
        Vars.content.init();
        Vars.world = new World();
        Vars.net = new Net(null);
        Vars.player = Player.create();
        Groups.init();
        Groups.resize(-80f, -80f, 480f, 480f);
        Vars.indexer = new BlockIndexer();
        Vars.controlPath = new ControlPathfinder();
        Vars.pathfinder = new Pathfinder();
        Vars.world.resize(40, 40).fill();
        Vars.world.beginMapLoad();
        Vars.state.rules.unitCapVariable = false;
        Vars.net.setClientConnected();
    }

    @SuppressWarnings("unchecked")
    static void checkDumps(Path dir) throws Exception {
        try (var in = new DataInputStream(Files.newInputStream(dir.resolve("unit-dumps.bin")))) {
            int errors = 0, allowed = 0;
            int sites = in.readInt();
            for (int i = 0; i < sites; i++) {
                var tile = Vars.world.tile(in.readInt());
                tile.setFloor(Vars.content.block(in.readShort()).asFloor());
                tile.setBlock(Vars.content.block(in.readShort()), Team.sharded, 0);
                tile.data = in.readByte();
                boolean open = in.readBoolean();
                if (tile.build instanceof DoorBuild door) door.open = open;
            }
            int cases = in.readInt();
            for (int i = 0; i < cases; i++) {
                var unit = Vars.content.unit(in.readShort()).create(Team.sharded);
                unit.set(in.readFloat(), in.readFloat());
                unit.rotation(in.readFloat());
                unit.elevation(in.readFloat());
                Vars.state.rules.unitCap = in.readInt();
                Vars.state.rules.bannedUnits.clear();
                if (in.readBoolean()) Vars.state.rules.bannedUnits.add(unit.type);
                Groups.unit.clear();
                Groups.unit.tree().clear();
                int otherId = in.readShort();
                float dx = in.readFloat(), dy = in.readFloat(), elevation = in.readFloat();
                if (otherId >= 0) {
                    var other = Vars.content.unit(otherId).create(Team.crux);
                    other.set(unit.x + dx, unit.y + dy);
                    other.elevation(elevation);
                    Groups.unit.add(other);
                    Groups.unit.tree().insert(other);
                }
                boolean rust = in.readBoolean();
                boolean official = new UnitPayload(unit).dump();
                if (official) allowed++;
                if (rust != official) {
                    if (errors++ < 18) System.err.printf(
                        "case=%d type=%s at=(%.2f,%.2f) rot=%.1f elev=%.3f other=%d(%.2f,%.2f,%.3f) cap=%d bans=%d Oxide=%b JAR=%b%n",
                        i, unit.type.name, unit.x, unit.y, unit.rotation, unit.elevation,
                        otherId, dx, dy, elevation, Vars.state.rules.unitCap,
                        Vars.state.rules.bannedUnits.size, rust, official);
                }
            }
            if (in.read() != -1 || errors != 0 || cases < 1000 || allowed == 0 || allowed == cases) {
                throw new AssertionError("UnitPayload.dump cases=" + cases + " allowed=" + allowed + " errors=" + errors);
            }
            System.out.println("OK UnitPayload.dump cases=" + cases + " allowed=" + allowed);
        }
    }

    @SuppressWarnings("unchecked")
    static void checkCarrier() {
        Vars.state.rules.unitCap = 0;
        Vars.state.rules.bannedUnits.clear();
        var carrier = Vars.content.unit(52).create(Team.sharded);
        var holder = (Payloadc)carrier;
        var passenger = new UnitPayload(Vars.content.unit(0).create(Team.sharded));
        Groups.unit.clear();
        Groups.unit.tree().clear();
        carrier.set(48f, 80f);
        if (holder.dropUnit(passenger)) throw new AssertionError("unit dropped through wall");
        carrier.set(160f, 80f);
        if (!holder.dropUnit(passenger)) throw new AssertionError("passenger counted twice");
        for (int i = 0; i < 2; i++) {
            var heavy = Vars.content.unit(3).create(Team.crux);
            heavy.set(carrier);
            Groups.unit.add(heavy);
            Groups.unit.tree().insert(heavy);
            if (holder.dropUnit(passenger) != (i == 0)) throw new AssertionError("large unit overlap");
        }
        System.out.println("OK PayloadComp.dropUnit wall, full cap and crowding");
    }

    static final class Delivery extends Net {
        byte[] record = new byte[0];
        Delivery(){ super(null); }
        public boolean active(){ return true; }
        public boolean client(){ return false; }
        public boolean server(){ return true; }
        @Override public void send(Object packet, boolean reliable){
            if(!(packet instanceof UnitSpawnCallPacket spawn) || reliable || record.length > 0)
                throw new AssertionError("unexpected release packet "+packet);
            var bytes = new ByteArrayOutputStream();
            bytes.write(Net.getPacketId(spawn));
            spawn.write(new arc.util.io.Writes(new DataOutputStream(bytes)));
            record = bytes.toByteArray();
        }
    }

    static long peek(){
        var rand = arc.math.Mathf.rand;
        return new arc.math.Rand(rand.getState(0), rand.getState(1)).nextLong();
    }

    /** Use the sampled delivery point from each lane to isolate creation
     * and discharge. A rejected attempt should leave the passenger intact. */
    @SuppressWarnings("unchecked")
    static void discharge(Path dir) throws Exception {
        var net = new Delivery();
        Vars.net = net;
        Vars.state.rules.bannedUnits.clear();
        int count=0, launches=0, admission=0, created=0, next=0, velocity=0, records=0;
        var mismatches = new java.util.TreeMap<Integer,Integer>();
        var drawCounts = new java.util.TreeMap<String,Integer>();
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("discharge.bin"))))){
            while(in.available()>0){
                short kind=in.readShort(), block=in.readShort();
                Team team=Team.get(in.readUnsignedByte());
                Vars.state.rules.unitCap=in.readInt();
                long seed=in.readLong(), creation=in.readLong();
                int id=in.readInt();
                var floor=Vars.content.block(in.readShort()).asFloor();
                float x=in.readFloat(), y=in.readFloat(), rot=in.readFloat(), vx=in.readFloat(), vy=in.readFloat();
                boolean expected=in.readBoolean();
                long state=in.readLong();
                byte[] bytes=in.readNBytes(in.readUnsignedShort());
                Groups.clear();
                Groups.unit.tree().clear();
                Vars.state.teams=new mindustry.game.Teams();
                Vars.world.tileWorld(x,y).setFloor(floor);
                net.record=new byte[0];
                arc.math.Mathf.rand.setSeed(seed);
                var u=Vars.content.unit(kind).create(team);
                long initial=peek();
                if(initial!=creation) created++;
                u.id(id);
                u.set(x,y);
                u.rotation(rot);
                u.vel.set(1.25f,-.75f);
                boolean result=new UnitPayload(u).dump();
                long last=peek();
                if(result) launches++;
                if(result!=expected) admission++;
                if(last!=state) next++;
                if(vx!=u.vel.x || vy!=u.vel.y) velocity++;
                int offset=java.util.Arrays.mismatch(bytes,net.record);
                if(offset>=0) {
                    mismatches.merge(offset,1,Integer::sum);
                    if(records++<6) System.err.println("type="+kind+" team="+team+" block="+block+" offset="+offset+
                        " Rust="+java.util.HexFormat.of().formatHex(bytes)+" JAR="+java.util.HexFormat.of().formatHex(net.record));
                }
                int a=-1,b=-1;
                var seq=new arc.math.Rand(seed);
                for(int j=0;j<20;j++){
                    long r=seq.nextLong();
                    if(r==initial)a=j;
                    if(r==last)b=j;
                }
                drawCounts.merge(team.id+"/"+a+"/"+(b-a),1,Integer::sum);
                count++;
            }
        }
        if(count!=402 || launches!=284 || admission+created+next+velocity+records!=0){
            System.err.println("offsets="+mismatches+" draws="+drawCounts);
            throw new AssertionError("cases="+count+" launches="+launches+" admission="+admission+" creation="+created+
                " next="+next+" velocity="+velocity+" records="+records);
        }
        System.out.println("OK passenger discharge cases="+count+" spawns="+launches);
    }

    static void equal(DataInputStream in,int kind,String field,float jar)throws IOException{
        float rust=in.readFloat();
        if(jar!=rust)throw new AssertionError("Oct passenger="+kind+" "+field+" Rust="+rust+" JAR="+jar);
    }

    @SuppressWarnings("unchecked")
    static void drops(Path dir)throws Exception{
        var net=new Delivery();
        Vars.net=net;
        Vars.state.rules.unitCap=1;
        int cases=0, feet=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("oct-drops.bin"))))){
            while(in.available()>0){
                Groups.clear();
                Groups.unit.tree().clear();
                Vars.state.teams=new mindustry.game.Teams();
                int kind=in.readShort();
                Vars.world.tile(28,28).setFloor(Vars.content.block(in.readShort()).asFloor());
                var carrier=Vars.content.unit(24).create(Team.sharded);
                carrier.rotation=in.readFloat();
                carrier.set(224f,224f);
                var u=Vars.content.unit(kind).create(Team.sharded);
                u.vel.set(.75f,-1.25f);
                u.team.data().updateCount(u.type,1);
                int before=u.id;
                arc.math.Mathf.rand.setSeed(in.readLong());
                boolean dropped=((Payloadc)carrier).dropUnit(new UnitPayload(u));
                if(!dropped || !u.isAdded() || u.id==before || u.rotation!=carrier.rotation || peek()!=in.readLong() || net.record.length!=0)
                    throw new AssertionError("Oct cargo "+u.type+" release or random state");
                equal(in,kind,"x",u.x);
                equal(in,kind,"y",u.y);
                equal(in,kind,"vx",u.vel.x);
                equal(in,kind,"vy",u.vel.y);
                int n=in.readUnsignedByte();
                if(u instanceof Legsc walker){
                    if(walker.legs().length!=n)throw new AssertionError("leg count");
                    equal(in,kind,"base",walker.baseRotation());
                    equal(in,kind,"distance",walker.totalLength());
                    for(var leg : walker.legs()){
                        equal(in,kind,"foot x",leg.base.x);
                        equal(in,kind,"foot y",leg.base.y);
                        feet++;
                    }
                }else if(n!=0)throw new AssertionError("unexpected legs "+kind);
                cases++;
            }
        }
        if(cases!=52 || feet==0)throw new AssertionError("incomplete drop coverage");
        System.out.println("OK Oct drops="+cases+" feet="+feet);
    }

    public static void main(String[] args) throws Exception {
        init();
        checkDumps(Path.of(args[0]));
        checkCarrier();
        discharge(Path.of(args[0]));
        drops(Path.of(args[0]));
        CheckCarriedActivity.compare(Path.of(args[0]));
        CheckDropCaps.compare(Path.of(args[0]));
    }
}
