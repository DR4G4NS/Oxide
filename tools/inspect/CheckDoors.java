import arc.math.Mathf;
import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.Blocks;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.LAccess;
import mindustry.world.blocks.defense.AutoDoor.AutoDoorBuild;

/** Compare gate changes in group order with decoded server calls, sensor
 * readings, full building sync bodies and reloads from the same state. */
public final class CheckDoors {
    static int cases,ticks,checks,disabled,opened,closed,active,reads;

    static void state(DataInputStream in,AutoDoorBuild b,int tick)throws Exception{
        CheckForce.same("enabled",in.readFloat(),(float)b.sense(LAccess.enabled));
        CheckForce.same("solid",in.readFloat(),(float)b.sense(LAccess.solid));
        byte[] expected=in.readNBytes(in.readUnsignedShort());
        var bytes=new ByteArrayOutputStream();
        b.writeSync(new Writes(new DataOutputStream(bytes)));
        if(!Arrays.equals(bytes.toByteArray(),expected))
            CheckForce.mismatch("door sync",Arrays.toString(expected),Arrays.toString(bytes.toByteArray()));
        if(tick%60==0){
            var source=new DataInputStream(new ByteArrayInputStream(expected));
            var copy=(AutoDoorBuild)b.block.newBuilding().create(b.block,b.team);
            copy.tile=b.tile;
            copy.readAll(new Reads(source),b.version());
            if(source.available()!=0 || copy.open!=b.open || copy.enabled!=b.enabled)
                throw new AssertionError(CheckForce.label+" door readback");
            reads++;
        }
        checks++;
        if(!b.enabled)disabled++;
        if(b.open)active++;
    }

    static void packet(DataInputStream in,AutoDoorBuild b)throws Exception{
        var call=new AutoDoorToggleCallPacket();
        var body=new DataInputStream(new ByteArrayInputStream(in.readNBytes(5)));
        call.read(new Reads(body),5);
        call.handled();
        if(body.available()!=0 || call.tile!=b.tile || call.open!=b.open)
            throw new AssertionError(CheckForce.label+" toggle "+call.tile+" "+call.open+" vs "+b.tile+" "+b.open);
        if(b.open)opened++;else closed++;
    }

    static void run(DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        Vars.world.resize(40,40).fill();
        Groups.resize(-48,-48,416,416);
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=false;
        var doors=new AutoDoorBuild[6];
        var before=new boolean[doors.length];
        var bodies=new Unit[doors.length];
        Mathf.rand.setSeed(in.readLong());
        Time.time=in.readFloat();
        Time.setInternalTime(Time.time);
        for(int i=0;i<doors.length;i++){
            var t=Vars.world.tile(in.readInt());
            t.setBlock(Blocks.blastDoor,Team.sharded,0);
            t.build.updateProximity();
            doors[i]=(AutoDoorBuild)t.build;
        }
        if(in.readLong()!=Mathf.rand.nextLong())throw new AssertionError("door constructor random stream");
        for(int i=0;i<bodies.length;i++){
            var u=bodies[i]=Vars.content.unit(in.readShort()).create(Team.get(in.readUnsignedByte()));
            u.id=530+i;
            u.set(160f,160f);
            u.add();
        }
        for(int tick=1;tick<=960;tick++){
            CheckForce.label="case="+cases+" tick="+tick;
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            Vars.state.updateId++;
            for(int i=0;i<bodies.length;i++){
                before[i]=doors[i].open;
                doors[i].enabled=in.readBoolean();
                bodies[i].set(in.readFloat(),in.readFloat());
                bodies[i].elevation=in.readFloat();
            }
            Vars.state.teams.updateTeamStats();
            Groups.build.update();
            int count=in.readUnsignedByte();
            for(int i=0;i<doors.length;i++){
                var b=doors[i];
                if(before[i]!=b.open){
                    if(count--==0)throw new AssertionError(CheckForce.label+" missing call "+b+" "+b.open+" "+bodies[i]);
                    packet(in,b);
                }
            }
            if(count!=0)throw new AssertionError(CheckForce.label+" extra calls "+count);
            for(var b:doors)state(in,b,tick);
            ticks++;
        }
        cases++;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Vars.pathfinder=new Pathfinder();
        Vars.controlPath=new ControlPathfinder();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"doors.bin"))))){
            for(int i=0;i<8;i++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing door data");
        }
        if(CheckForce.errors!=0)throw new AssertionError("door mismatches "+CheckForce.errors);
        System.out.printf("OK automatic doors build=%s cases=%d ticks=%d states=%d disabled=%d opened=%d closed=%d active=%d reads=%d%n",
            Version.buildString(),cases,ticks,checks,disabled,opened,closed,active,reads);
    }
}
