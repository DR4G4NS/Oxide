import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.GameState;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.payloads.*;
import mindustry.world.blocks.payloads.PayloadDeconstructor.PayloadDeconstructorBuild;

/** A moving work slot runs on the carrier's power graph, disconnected
 * from the building that now occupies its original position. */
public final class CheckAirRecycling {
    final Map<String,Integer> errors=new TreeMap<>();
    int layouts,steps,charged,refunds,bodies;
    String at;
    void compare(String key,float rust,float jar) {
        if(rust!=jar && errors.merge(key,1,Integer::sum)<=2)
            System.err.println(at+" "+key+" Rust="+rust+" JAR="+jar);
    }
    static int stage(PayloadDeconstructorBuild d) {
        return d.getPayload()!=null?1:d.deconstructing!=null?2:0;
    }
    void layout(DataInputStream in)throws Exception{
        int block=in.readShort(), kind=in.readUnsignedByte(), mode=in.readUnsignedByte();
        Vars.state=new GameState();
        Groups.init();
        Groups.resize(-250,-250,820,820);
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        var carrier=Vars.content.unit(24).create(Team.sharded);
        carrier.set(100f,100f);
        carrier.snapInterpolation();
        var hold=(Payloadc)carrier;
        var machine=CheckAirPower.load(block,0,0);
        var d=(PayloadDeconstructorBuild)machine.build;
        CheckCargoSensors.load(d,kind);
        d.items.clear();
        d.payRotation=27f;
        if(kind<=2)d.payVector.set(6,8);
        var bank=CheckAirPower.load(306,0,4);
        hold.addPayload(machine);
        hold.addPayload(bank);
        if(mode!=1)hold.addPayload(CheckAirPower.load(410,0,0));
        if(hold.payloadUsed()>carrier.type.payloadCapacity)throw new AssertionError("oversized hold");
        Time.time=0f;
        for(int tick=0;tick<540;tick++){
            d.enabled=mode!=3 || tick>=80;
            Vars.state.rules.unitPayloadUpdate=switch(mode){
                case 2 -> tick<33 || tick>=271;
                case 3 -> tick>13;
                default -> true;
            };
            Time.delta=new float[]{1,0.5f,1.5f,0.75f,1.25f}[tick%5];
            Time.time+=Time.delta;
            // Control incoming velocity so autonomous steering or random
            // idle drift on the preceding tick cannot change the fixture.
            carrier.set(100f+tick%40,100f+tick/40);
            carrier.vel.set(0.25f,-0.5f);
            carrier.update();
            at=block+" kind="+kind+" mode="+mode+" t="+tick;
            compare("x",in.readFloat(),d.payVector.x);
            compare("y",in.readFloat(),d.payVector.y);
            compare("angle",in.readFloat(),d.payRotation);
            compare("progress",in.readFloat(),d.progress);
            compare("supply",in.readFloat(),d.power.status);
            compare("battery",in.readFloat(),bank.build.power.status);
            compare("stage",in.readUnsignedByte(),stage(d));
            var cargo=d.getPayload()!=null?d.getPayload():d.deconstructing;
            var passenger=cargo instanceof UnitPayload up ? up.unit : null;
            compare("passengerX",in.readFloat(),passenger==null?-1f:passenger.x);
            compare("passengerY",in.readFloat(),passenger==null?-1f:passenger.y);
            compare("passengerAngle",in.readFloat(),passenger==null?-1f:passenger.rotation);
            compare("efficiency",in.readUnsignedByte(),(int)(d.efficiency*255f));
            if(d.efficiency>0)charged++;
            for(int id=0;id<22;id++){
                int amount=d.items.get(Vars.content.item(id));
                compare("inventory",in.readInt(),amount);
                if(amount>0)refunds++;
            }
            if(tick%30==29){
                var raw=new DataInputStream(new ByteArrayInputStream(in.readNBytes(in.readInt())));
                Payload payload=Payload.read(Reads.get(raw));
                if(!(payload instanceof BuildPayload build) || raw.available()!=0)
                    throw new AssertionError(at+" payload framing");
                var copy=(PayloadDeconstructorBuild)build.build;
                compare("savedStage",stage(copy),stage(d));
                compare("savedProgress",copy.progress,d.progress);
                compare("savedRefunds",copy.items.total(),d.items.total());
                if(!Arrays.equals(copy.accum,d.accum))compare("accum",1,0);
                bodies++;
            }
            steps++;
        }
        layouts++;
    }
    static void check(Path dir)throws Exception{
        var probe=new CheckAirRecycling();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("air-scrap.bin"))))){
            while(in.available()>0)probe.layout(in);
        }
        System.out.println("Aerial recycling layouts="+probe.layouts+" steps="+probe.steps+" powered="+probe.charged
            +" stocked="+probe.refunds+" bodies="+probe.bodies);
        if(probe.layouts!=32 || probe.steps!=17280 || probe.charged!=597 || probe.refunds!=24774 || probe.bodies!=576)
            throw new AssertionError("incomplete aerial recycling matrix");
        if(!probe.errors.isEmpty())throw new AssertionError(probe.errors);
    }
    public static void main(String[] args)throws Exception{
        CheckAirPower.init();
        check(Path.of(args[0]));
    }
}
