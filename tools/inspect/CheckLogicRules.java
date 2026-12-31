import arc.Core;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Rules;
import mindustry.gen.SetRulesCallPacket;
import mindustry.io.JsonIO;
import mindustry.logic.*;
import mindustry.net.Net;

/** Execute privileged programs, including values computed at run time.
 * Compare the live rules, the checkpoint projection and generated calls. */
public final class CheckLogicRules {
    static int broadcasts;
    static final Map<String,Integer> errors = new TreeMap<>();

    static void mismatch(String key, String source, String message) {
        if (errors.merge(key,1,Integer::sum) <= 8)
            System.err.println(key+" "+source.replace('\n',';')+" "+message);
    }

    static void content(Path dir) throws IOException {
        int names = 0, literals = 0, lookup = 0;
        Vars.state.rules = new Rules();
        var rules = Vars.state.rules;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("rule-content.bin"))))) {
            while (in.available() != 0) {
                var source = in.readUTF();
                var asm = LAssembler.assemble(source,true);
                var exec = new LExecutor();
                exec.load(asm);
                if (asm.instructions.length != 6) throw new AssertionError(source);
                for (int i=0; i<6; i++) {
                    exec.runOnce();
                    if (i==1 || i==4) {
                        int block = rules.bannedBlocks.isEmpty() ? -1 : rules.bannedBlocks.first().id;
                        int unit = rules.bannedUnits.isEmpty() ? -1 : rules.bannedUnits.first().id;
                        int b = in.readShort(), u = in.readShort();
                        if (block != b || unit != u)
                            mismatch(i==1 ? "literal" : "lookup",source,"Rust="+b+"/"+u+" JAR="+block+"/"+unit);
                        if (block>=0 || unit>=0) {
                            if (i==1) literals++; else lookup++;
                        }
                    } else if (rules.bannedBlocks.size + rules.bannedUnits.size != 0) {
                        throw new AssertionError(source);
                    }
                }
                names++;
            }
        }
        if (names != 517 || literals != 509 || lookup != 318) throw new AssertionError("rule content coverage");
        System.out.println("Rule content names="+names+" literals="+literals+" mapped="+lookup);
    }

    static void check(Path dir) throws IOException {
        var original = Vars.net;
        Vars.net = new Net(null) {
            public boolean active(){ return true; }
            public boolean server(){ return true; }
            public boolean client(){ return false; }
            public void send(Object packet, boolean reliable){
                if (packet instanceof SetRulesCallPacket) broadcasts++;
                else throw new AssertionError(packet);
            }
        };
        int count=0, instructions=0, bans=0;
        var seen = EnumSet.noneOf(LogicRule.class);
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("logic-rules.bin"))))) {
            var initial = in.readUTF();
            while (in.available() != 0) {
                Vars.state.rules = JsonIO.read(Rules.class, initial);
                Vars.state.wave = 5;
                Vars.state.wavetime = 173;
                broadcasts = 0;
                String source = in.readUTF();
                String key = source.substring(source.lastIndexOf("setrule ")+8).split(" ")[0];
                seen.add(LogicRule.valueOf(key));
                var asm = LAssembler.assemble(source,true);
                var exec = new LExecutor();
                exec.load(asm);
                if (in.readInt() != asm.instructions.length) throw new AssertionError("assembly "+source);
                for (int i=0; i<asm.instructions.length; i++) exec.runOnce();
                instructions += asm.instructions.length;
                if (in.readInt() != Vars.state.wave) mismatch("wave",source,"JAR="+Vars.state.wave);
                if (in.readFloat() != Vars.state.wavetime) mismatch("time",source,"JAR="+Vars.state.wavetime);
                if (in.readUnsignedByte() != broadcasts) mismatch("broadcast",source,"JAR="+broadcasts);
                for (String phase : new String[]{"live","save"}) {
                    var rust = JsonIO.read(Rules.class, in.readUTF());
                    try {
                        CheckLiveRules.match(key,Vars.state.rules,rust);
                    } catch (AssertionError e) {
                        mismatch(phase+"/"+key,source,e.getMessage());
                    }
                }
                bans += Vars.state.rules.bannedBlocks.size + Vars.state.rules.bannedUnits.size;
                count++;
            }
            content(dir);
        } finally {
            Vars.net = original;
        }
        String report="Logic rules fields="+seen.size()+" programs="+count+" instructions="+instructions+" bans="+bans;
        if (!errors.isEmpty() || seen.size()!=LogicRule.all.length || count!=317 || instructions!=654 || bans!=26)
            throw new AssertionError(report+" mismatches="+errors);
        System.out.println(report);
    }

    public static void main(String[] args) throws IOException {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Core.files = new arc.mock.MockFiles();
        Vars.waves = new mindustry.game.Waves();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        check(Path.of(args[0]));
    }
}
