import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.*;
import mindustry.gen.*;

/** Compare entire unit records at spawn and during controller updates. */
public final class CheckUnitFocus {
    static int samples;
    static String compare(DataInputStream in, Unit unit, int tick) throws IOException {
        if(tick>2 && tick%30!=0)return null;
        int length=in.readUnsignedShort();
        byte[] rust=in.readNBytes(length);
        if(rust.length!=length)throw new EOFException();
        var bytes=new ByteArrayOutputStream();
        unit.writeSync(Writes.get(new DataOutputStream(bytes)));
        byte[] jar=bytes.toByteArray();
        int first=Arrays.mismatch(rust,jar);
        samples++;
        if(first==-1)return null;
        var hex=HexFormat.of();
        return "sync byte="+first+" Rust="+hex.formatHex(rust)+" JAR="+hex.formatHex(jar);
    }

    static void verify(Path dir) throws IOException {
        int cases=0, detached=0, errors=0;
        Set<String> seen=new HashSet<>();
        Vars.state.rules.waves=true;
        Vars.state.rules.unitCap=1000;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(
                dir.resolve("first-sync-"+Version.buildString()+".bin"))))){
            while(in.available()>0){
                int mode=in.readUnsignedByte();
                var type=Vars.content.unit(in.readShort());
                var team=Team.get(in.readUnsignedByte());
                int size=in.readUnsignedShort();
                var rust=in.readNBytes(size);
                if(size!=rust.length)throw new EOFException();
                var header=new DataInputStream(new ByteArrayInputStream(rust));
                Vars.state.rules.pvp=mode==2;
                Vars.state.rules.teams.get(team).rtsAi=mode==3;
                var unit=type.create(team);
                // A detached BlockUnit has no slot in Groups.sync.
                if(unit instanceof BlockUnitc){
                    if(unit.isAdded() || size!=0)throw new AssertionError("detached turret has a snapshot");
                    detached++;
                    continue;
                }
                unit.id=header.readInt();
                unit.set(96f,207f);
                unit.rotation=137f;
                unit.add();
                var bytes=new ByteArrayOutputStream();
                try(var out=new DataOutputStream(bytes)){
                    out.writeInt(unit.id);
                    out.writeByte(unit.classId());
                    unit.writeSync(Writes.get(out));
                }
                byte[] jar=bytes.toByteArray();
                int first=Arrays.mismatch(rust,jar);
                if(first!=-1){
                    errors++;
                    String label=mode+"/"+type.name;
                    if(seen.add(label) && seen.size()<=25){
                        var hex=HexFormat.of();
                        System.err.println(label+" controller="+unit.controller().getClass().getSimpleName()
                            +" byte="+first+" Rust="+hex.formatHex(rust)+" JAR="+hex.formatHex(jar));
                    }
                }
                if(unit.isAdded())unit.remove();
                cases++;
            }
        }
        if(cases!=272 || detached!=8 || errors!=0)throw new AssertionError("initial sync cases="+cases+" errors="+errors);
        System.out.println("OK initial sync build="+Version.buildString()+" types=70 roles=4 detached="+detached+" records="+cases);
    }
}
