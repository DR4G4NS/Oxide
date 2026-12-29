import arc.Core;
import arc.util.serialization.JsonReader;
import java.io.*;
import java.lang.reflect.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.*;
import mindustry.gen.SetRulesCallPacket;
import mindustry.io.JsonIO;
import mindustry.net.ArcNetProvider;

/** Exercise the operator's Json.readField and the subsequent PlayEvent's
 * readFields separately. Reading one TeamRule can create lazy defaults. */
final class CheckTeamEdits {
    private final Field[] fields=Arrays.stream(Rules.TeamRule.class.getFields())
        .filter(field->!Modifier.isStatic(field.getModifiers())).toArray(Field[]::new);
    private int compared,wrong;
    private final Set<String> errors=new TreeSet<>();

    private void compare(String step,Rules expected,Rules decoded) throws Exception {
        for(var team:Team.all){
            var a=expected.teams.get(team);
            var b=decoded.teams.get(team);
            for(var field:fields){
                compared++;
                var want=field.get(a);
                var got=field.get(b);
                if(!Objects.equals(want,got)){
                    wrong++;
                    if(errors.add(step+"/"+field.getName()) && errors.size()<10)
                        System.err.println(step+" team="+team.id+" "+field.getName()+" expected="+want+" got="+got);
                }
            }
        }
    }

    static void check(Path dir) throws Exception {
        var probe=new CheckTeamEdits();
        var codec=new ArcNetProvider.PacketSerializer();
        var names=new HashSet<String>();
        int frames=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("team-edits.bin"))))){
            String base=in.readUTF();
            for(var mode:Gamemode.all){
                var live=CheckLiveRules.hosted(base,mode);
                probe.compare("map",live,JsonIO.read(Rules.class,in.readUTF()));
                names.clear();
                for(int i=0;i<26;i++){
                    String key=in.readUTF();
                    if(!names.add(key))throw new AssertionError(key);
                    var patch=new JsonReader().parse(in.readUTF());
                    JsonIO.json.readField(live,"teams",patch);
                    int len=in.readUnsignedShort();
                    var buf=ByteBuffer.wrap(in.readNBytes(len));
                    var packet=(SetRulesCallPacket)codec.read(buf);
                    if(buf.hasRemaining() || buf.limit()!=len)throw new AssertionError("packet "+key);
                    packet.handled();
                    var loaded=JsonIO.read(Rules.class,in.readUTF());
                    // Compare presence before get() materializes all 256 rows.
                    CheckLiveRules.match("team packet "+key,live,packet.rules);
                    CheckLiveRules.match("saved teams "+key,live,loaded);
                    probe.compare("live",live,packet.rules);
                    probe.compare("reload",live,loaded);
                    var next=CheckLiveRules.hosted(base,mode);
                    JsonIO.json.readFields(next,patch);
                    probe.compare("restart",next,loaded);
                    frames++;
                }
                if(!names.remove("clear") || !names.remove("all") || names.size()!=probe.fields.length)
                    throw new AssertionError("missing edits "+names);
                for(var field:probe.fields)if(!names.contains(field.getName()))
                    throw new AssertionError(field.getName());
            }
            if(in.read()!=-1)throw new AssertionError("trailing team edits");
        }
        if(probe.wrong!=0 || probe.compared!=2426880 || frames!=130)
            throw new AssertionError("team mismatches="+probe.wrong+" of "+probe.compared+" frames="+frames);
        System.out.println("Team edits frames="+frames+" fields="+names.size()+" comparisons="+probe.compared);
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Vars.waves=new Waves();
        Core.files=new arc.mock.MockFiles();
        check(Path.of(args[0]));
    }
}
