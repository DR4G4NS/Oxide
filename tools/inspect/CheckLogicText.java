import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.logic.*;

/** Compare after each instruction, even while waiting for the low half of a UTF-16 pair. */
public final class CheckLogicText {
    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        arc.Core.files = new arc.mock.MockFiles();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        int programs = 0, steps = 0, units = 0, differences = 0, partial = 0;
        var path = Path.of(args[0],"text.bin");
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))) {
            for (; programs<196; programs++) {
                String code = in.readUTF();
                var exec = new LExecutor();
                exec.team = Team.sharded;
                exec.load(LAssembler.assemble(code,false));
                if (in.readUnsignedShort()!=exec.instructions.length) throw new AssertionError("instruction count at "+programs);
                for (int i=0; i<exec.instructions.length; i++) {
                    exec.runOnce();
                    steps++;
                    char[] rust = new char[in.readUnsignedShort()];
                    for (int j=0; j<rust.length; j++) rust[j]=in.readChar();
                    char[] jar = exec.textBuffer.toString().toCharArray();
                    units += jar.length;
                    if (jar.length>0 && Character.isHighSurrogate(jar[jar.length-1])) partial++;
                    int pos = Arrays.mismatch(rust,jar);
                    if (pos>=0 && ++differences<=12)
                        System.err.println("program="+programs+" step="+i+" offset="+pos+" Rust="
                            +(pos>=rust.length?-1:(int)rust[pos])+" JAR="+(pos>=jar.length?-1:(int)jar[pos]));
                }
            }
            if (in.read()!=-1) throw new AssertionError("extra print data");
        }
        if (differences!=0) throw new AssertionError("text differences="+differences+" checks="+steps+" units="+units);
        System.out.println("OK logic text build="+Version.buildString()+" programs="+programs+" steps="+steps
            +" units="+units+" partial="+partial);
    }
}
