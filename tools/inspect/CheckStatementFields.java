import arc.Core;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.gen.LogicIO;
import mindustry.logic.*;
import mindustry.logic.LExecutor.*;

/** Match every registered statement at the headless execution boundary.
 * Compare placement in the instruction stream separately from effects.
 * An invalid statement still occupies a slot. A gated statement can be absent.
 */
public final class CheckStatementFields {
    private static Map<String,Boolean> registered(){
        var entries=new LinkedHashMap<String,Boolean>();
        for(var factory:LogicIO.allStatements){
            var statement=factory.get();
            var output=new StringBuilder();
            statement.write(output);
            if(entries.put(output.toString(),statement.privileged())!=null)
                throw new AssertionError("duplicate statement "+output);
        }
        return entries;
    }

    private static String text(LStatement statement) {
        var buffer=new StringBuilder();
        statement.write(buffer);
        return buffer.toString();
    }

    /** Discover each enum's actual wire position by changing one field
     * at a time. Include inherited fields such as the uradar filters. */
    private static SortedSet<String> enums() throws Exception {
        var rows = new TreeSet<String>();
        for(var factory:LogicIO.allStatements){
            var base=factory.get();
            var tokens=text(base).split(" ");
            for(var field:base.getClass().getFields()){
                if(!field.getType().isEnum() || java.lang.reflect.Modifier.isStatic(field.getModifiers()))continue;
                var values=new StringJoiner(" ");
                int index=-1;
                for(var entry:field.getType().getEnumConstants()){
                    var changed=factory.get();
                    field.set(changed,entry);
                    var serialized=text(changed).split(" ");
                    if(serialized.length!=tokens.length)throw new AssertionError(field);
                    for(int i=1;i<tokens.length;i++)if(!tokens[i].equals(serialized[i])){
                        if(index!=-1 && index!=i)throw new AssertionError(field);
                        index=i;
                    }
                    values.add(((Enum<?>)entry).name());
                }
                if(index!=-1)rows.add(tokens[0]+"\t"+index+"\t"+values);
            }
        }
        return rows;
    }

    // These instructions do no work on an unmodified headless server.
    private static boolean inert(LInstruction op){
        return op instanceof ControlI c && c.type.params.length==0 ||
            op instanceof NoopI || op instanceof CutsceneI || op instanceof EffectI ||
            op instanceof PlaySoundI || op instanceof PlayMusicI || op instanceof ClientDataI ||
            op instanceof SyncI sync && sync.variable.constant;
    }

    private static int lookups(DataInputStream in) throws IOException {
        int checked=0;
        for(var type:mindustry.ctype.ContentType.all){
            var exec=new LExecutor();
            exec.load(LAssembler.assemble("set result 13; lookup "+type.name()+" result index",false));
            for(int i=-2;i<=449;i++){
                int key=i==449?65536:i;
                exec.optionalVar("index").setnum(key);
                exec.runOnce();
                exec.runOnce();
                var v=exec.optionalVar("result");
                if(!v.isobj)throw new AssertionError(type+" did not overwrite the destination");
                int id=-1;
                if(v.obj() instanceof mindustry.ctype.Content c && c.getContentType()==type)id=c.id;
                else if(v.obj() instanceof mindustry.game.Team t && type==mindustry.ctype.ContentType.team)id=t.id;
                else if(v.obj()!=null)throw new AssertionError(type+" unexpected value "+v.obj());
                int expected=in.readShort();
                if(expected!=id)throw new AssertionError("lookup "+type+" "+key+" Rust="+expected+" JAR="+id);
                checked++;
            }
        }
        return checked;
    }

    static void check(Path dir) throws Exception {
        var remaining=registered();
        int kinds=remaining.size(), jobs=0, errors=0, absent=0, passive=0;
        var seen=new HashSet<String>();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("logic-fields-"+Version.buildString()+".bin"))))){
            var fields=enums();
            int listed=in.readUnsignedShort();
            if(listed!=fields.size())throw new AssertionError("expected "+fields.size()+" enum fields");
            for(String field:fields)if(!in.readUTF().equals(field))throw new AssertionError(field);
            int outputs=lookups(in);
            if(outputs!=8136)throw new AssertionError("lookup count "+outputs);
            while(in.available()>0){
                String canonical=in.readUTF();
                if(!Boolean.valueOf(in.readBoolean()).equals(remaining.remove(canonical)))
                    throw new AssertionError("different fields or privileges for "+canonical);
                int count=in.readUnsignedShort();
                while(count-->0){
                    String line=in.readUTF();
                    boolean world=in.readBoolean();
                    Vars.state.rules.allowLogicData=in.readBoolean();
                    int expected=in.readUnsignedByte();
                    var pool=new ArrayList<String>();
                    for(int n=in.readUnsignedByte();n>0;n--)pool.add(in.readUTF());
                    var asm=LAssembler.assemble("set head 1\n"+line+"\nset tail 2",world);
                    var exec=new LExecutor();
                    exec.load(asm);
                    var actual=Arrays.stream(exec.vars).map(v->v.name).toList();
                    int steps=exec.instructions.length;
                    if(steps!=2 && steps!=3)throw new AssertionError("instruction count "+line);
                    int mode=steps==2 ? 0 : inert(exec.instructions[1]) ? 1 : 2;
                    if(mode==0)absent++;
                    if(mode==1)passive++;
                    if(expected!=mode || !actual.equals(pool)){
                        errors++;
                        if(seen.add(line) && seen.size()<80)System.err.println("line=["+line+"] world="+world+
                            " Rust="+expected+pool+" JAR="+mode+actual+" kind="+exec.instructions[1].getClass().getSimpleName());
                    }
                    jobs++;
                }
            }
        }
        if(!remaining.isEmpty() || kinds!=53 || jobs!=2610 || errors!=0)
            throw new AssertionError("statements="+kinds+" missing="+remaining.keySet()+" cases="+jobs+" errors="+errors+" variants="+seen.size());
        System.out.println("OK statement fields registered="+kinds+" cases="+jobs+" absent="+absent+" inert="+passive+" lookups=8136");
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        if(args.length==0){
            for(var e:registered().entrySet())
                System.out.println((e.getValue()?"world":"all")+"\t"+e.getKey().replaceFirst(" $"," [empty]"));
        }else if(args[0].equals("--enums")){
            enums().forEach(System.out::println);
        }else check(Path.of(args[0]));
    }
}
