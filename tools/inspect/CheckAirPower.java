import arc.Core;
import arc.util.Time;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.*;

/** Exercise the generated Payloadc component, including its private PowerGraph. */
public final class CheckAirPower {
    static int cases, levels, bodies, charged, discharged, errors;
    static String label;
    static final Set<String> problems = new HashSet<>();

    static void fail(String key, String message) {
        errors++;
        if(problems.add(key) && problems.size()<=32) System.err.println(label+" "+message);
    }

    static BuildPayload load(int block, int n, int mode) {
        var p=new BuildPayload(Vars.content.block(block),Team.sharded);
        var b=p.build;
        switch(block) {
            case 181 -> b.items.add(Vars.content.item(5),10);
            case 183 -> {
                b.items.add(Vars.content.item(4),9);
                b.items.add(Vars.content.item(5),6);
            }
            case 185 -> {
                b.items.add(Vars.content.item(2),9);
                b.items.add(Vars.content.item(4),9);
            }
            case 308 -> b.items.add(Vars.content.item(5),2);
            case 312 -> b.items.add(Vars.content.item(7),1);
            case 315, 316 -> {
                b.items.add(Vars.content.item(block == 315 ? 7 : 14),block == 315 ? 6 : 4);
                if(mode != 1) b.liquids.add(Vars.content.liquid(3),block == 315 ? 7f : 65f);
            }
        }
        if(b.block.consPower!=null && b.block.consPower.buffered) {
            b.power.status=new float[]{0f,0.0011f,0.013f,0.99975f,0.398f}[(mode+n)%5];
        }
        if(mode==2 && n==1) b.applyBoost(1.75f,85.25f);
        if(mode==3 && n==0) b.enabled=false;
        return p;
    }

    static void trace(DataInputStream in) throws Exception {
        int layout=in.readUnsignedByte(), mode=in.readUnsignedByte(), count=in.readUnsignedByte();
        Time.time=0;
        Vars.state=new GameState();
        Groups.init();
        Groups.resize(-250,-250,820,820);
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        boolean pilot=layout>=10 && layout<13;
        var carrier=Vars.content.unit(pilot?58+layout-10:24).create(Team.sharded);
        if(pilot) {
            var player=Player.create();
            player.team(Team.sharded);
            player.unit(carrier);
        }
        carrier.set(100f,100f);
        carrier.snapInterpolation();
        var hold=(Payloadc)carrier;
        for(int i=0;i<count;i++) {
            var cargo=load(in.readShort(),i,mode);
            if(!hold.canPickupPayload(cargo)) throw new AssertionError("capacity "+layout);
            hold.addPayload(cargo);
        }
        float last=0;
        for(int tick=0;tick<720;tick++) {
            Vars.state.rules.unitPayloadUpdate=switch(mode){
                case 0 -> true;
                case 1 -> tick<47;
                case 2 -> tick<110 || tick>=436;
                default -> tick>90;
            };
            Time.delta=new float[]{1f,0.5f,1.5f,0.75f,1.25f}[(tick+mode)%5];
            Time.time+=Time.delta;
            float previousX=carrier.x+carrier.vel.x*Time.delta, previousY=carrier.y+carrier.vel.y*Time.delta;
            carrier.update();
            float charge=0f;
            if(hold.payloads().size!=count) throw new AssertionError("lost payload "+layout);
            for(int i=0;i<count;i++) {
                var p=(BuildPayload)hold.payloads().get(i);
                var b=p.build;
                label="layout="+layout+" mode="+mode+" tick="+tick+" block="+b.block;
                if(b.x!=previousX || b.y!=previousY) throw new AssertionError(label+" attachment "+b.x+","+b.y+" at "+previousX+","+previousY+" vs "+carrier.x+","+carrier.y);
                float rust=in.readFloat(), java=b.power==null?0f:b.power.status;
                levels++;
                if(Float.floatToIntBits(java)!=Float.floatToIntBits(rust)) {
                    fail(b.block+"-level","power Rust="+rust+" JAR="+java+" ready="+b.shouldConsumePower);
                }
                if(b.block.consPower!=null && b.block.consPower.buffered)
                    charge+=b.power.status*b.block.consPower.capacity;
                if(tick==0||tick==1||tick==89||tick==110||tick==359||tick==360||tick==436||tick==719) {
                    byte[] body=in.readNBytes(in.readInt());
                    var bytes=new ByteArrayOutputStream();
                    Payload.write(p,Writes.get(new DataOutputStream(bytes)));
                    byte[] actual=bytes.toByteArray();
                    int at=Arrays.mismatch(body,actual);
                    if(at>=0) {
                        fail(b.block+"-body-"+at, "byte "+at+" Rust="+HexFormat.of().formatHex(body)+" JAR="+HexFormat.of().formatHex(actual));
                    }
                    var stream=new DataInputStream(new ByteArrayInputStream(body));
                    BuildPayload decoded=Payload.read(Reads.get(stream));
                    if(decoded.block()!=b.block || stream.available()!=0) throw new AssertionError(label+" incomplete payload");
                    if(mode==2 && tick==359) {
                        // Continue from the JAR's own bytes to preserve an independent reference.
                        var nativeBytes=new DataInputStream(new ByteArrayInputStream(actual));
                        hold.payloads().set(i,Payload.read(Reads.get(nativeBytes)));
                    }
                    bodies++;
                }
            }
            if(tick>0) {
                if(charge>last)charged++;
                if(charge<last)discharged++;
            }
            last=charge;
        }
        cases++;
    }

    static void init() throws Exception {
        Version.init();
        CheckPathfinder.init(40,40);
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Vars.collisions=new EntityCollisions();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        CheckPathfinder.pack();
        Vars.emptyTile=new Tile(Short.MAX_VALUE-20,Short.MAX_VALUE-20);
    }

    public static void main(String[] args) throws Exception {
        init();
        for(String name:new String[]{"air-power.bin","air-pilots.bin"}) {
            try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],name))))){
                while(in.available()>0)trace(in);
            }
        }
        if(errors!=0)throw new AssertionError("air power mismatches "+errors);
        CheckAirRecycling.check(Path.of(args[0]));
        CheckAirProduction.check(Path.of(args[0]));
        CheckIdleFlight.check(Path.of(args[0]));
        System.out.println("OK air power build="+Version.buildString()+" layouts="+cases+" states="+levels+" bodies="+bodies+" charged="+charged+" discharged="+discharged);
    }
}
