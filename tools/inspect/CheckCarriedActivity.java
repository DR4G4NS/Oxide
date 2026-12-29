import arc.math.Mathf;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.GameState;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.Payload;

/** A held passenger is a live unit. Only native deserialization creates cold mounts. */
public final class CheckCarriedActivity {
    private static int difference(DataInputStream input, byte[] actual, int kind, int trial, String stage)
        throws IOException {
        byte[] rust=input.readNBytes(input.readInt());
        int at=Arrays.mismatch(rust,actual);
        if(at<0)return 0;
        if(trial==1)System.err.printf("activity kind=%d phase=%s sizes=%d/%d byte=%d Rust=%d JAR=%d%n",
            kind,stage,rust.length,actual.length,at,at<rust.length?rust[at]:-1,at<actual.length?actual[at]:-1);
        return 1;
    }

    static void compare(Path dir) throws Exception {
        int beams=0, flight=0, times=0;
        int count=0, miners=0, mounts=0, held=0, released=0, cooldown=0;
        Vars.net=new Net(null);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("carried-controls.bin"))))){
            while(in.available()>0){
                int kind=in.readShort(), trial=in.readInt();
                long seed=in.readLong();
                boolean shooting=in.readBoolean();
                int tile=in.readInt();
                Groups.clear();
                Groups.unit.tree().clear();
                Vars.state=new GameState();
                Vars.state.rules.unitCapVariable=false;
                Vars.state.rules.unitCap=100;
                var cargo=Vars.content.unit(kind).create(Team.sharded);
                Vars.world.tiles.set(26,26,new Tile(26,26,cargo.type.naval?21:33,168,0));
                var carrier=Vars.content.unit(24).create(Team.sharded);
                carrier.set(208f,208f);
                carrier.rotation=72f;
                carrier.add();
                cargo.set(208f,208f);
                cargo.rotation=14f;
                cargo.add();
                cargo.aimX=322f;
                cargo.aimY=360f;
                cargo.isShooting=shooting;
                if(tile!=-1){
                    cargo.mineTile=Vars.world.tile(tile);
                    if(!cargo.validMine(cargo.mineTile))throw new AssertionError("invalid mine "+kind);
                    miners++;
                }
                for(int i=0;i<cargo.mounts.length;i++){
                    var m=cargo.mounts[i];
                    m.reload=4.5f+i;
                    m.aimX=307f+i;
                    m.aimY=324f-i;
                    m.shoot=trial==1 || (trial==2 && i%2==0);
                    m.rotate=trial==1 || (trial==2 && i%2!=0);
                }
                if(!((Payloadc)carrier).canPickup(cargo))throw new AssertionError("ineligible passenger "+cargo);
                Bullet beam=null;
                if(kind==8){
                    beam=Bullet.create();
                    beam.type=cargo.mounts[0].weapon.bullet;
                    beam.owner=trial==2?carrier:cargo;
                    beam.lifetime=90f;
                    beam.time=trial==0?12f:85f;
                    cargo.mounts[0].bullet=beam;
                }
                Mathf.rand.setSeed(seed);
                ((Payloadc)carrier).pickup(cargo);
                var raw=new ByteArrayOutputStream();
                var out=new Writes(new DataOutputStream(raw));
                Payload.write(((Payloadc)carrier).payloads().first(),out);
                if(beam!=null){
                    beams++;
                    float remaining=in.readFloat();
                    if(beam.lifetime-beam.time!=remaining){
                        System.err.println("Vela beam "+trial+" remaining Rust="+remaining+" JAR="+(beam.lifetime-beam.time));
                        times++;
                    }
                }
                held+=difference(in,raw.toByteArray(),kind,trial,"held");
                var passenger=((Payloadc)carrier).payloads().first();
                for(int step=1;step<=4;step++){
                    carrier.set(208f+step,208f-step);
                    carrier.rotation=72f+step;
                    passenger.set(carrier.x,carrier.y,carrier.rotation);
                    passenger.update(carrier,null);
                    raw.reset();
                    Payload.write(passenger,out);
                    held+=difference(in,raw.toByteArray(),kind,trial,"flight");
                    flight++;
                }
                carrier.set(208f,208f);
                if(!((Payloadc)carrier).dropLastPayload() || !cargo.isAdded())throw new AssertionError("drop "+kind);
                raw.reset();
                cargo.writeSync(out);
                released+=difference(in,raw.toByteArray(),kind,trial,"released");
                for(var m:cargo.mounts){
                    if(m.reload!=in.readFloat())cooldown++;
                    mounts++;
                }
                count++;
            }
        }
        String note="passenger activity cases="+count+" mining="+miners+" mounts="+mounts+" flight="+flight+" beams="+beams;
        if(count!=63 || miners!=4 || mounts!=171 || flight!=252 || beams!=3 || held+released+cooldown+times!=0)
            throw new AssertionError(note+" differences held="+held+" released="+released+" reload="+cooldown);
        System.out.println("OK "+note);
    }

    public static void main(String[] args) throws Exception {
        CheckPayloadDump.init();
        compare(Path.of(args[0]));
    }
}
