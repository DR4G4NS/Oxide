import arc.Core;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.logic.*;

/** Compare acceptance, branch destinations and typed values after individual instructions. */
public final class CheckLogicSource {
    private static String describe(Object value){
        if(value instanceof Double d)return "0x"+Long.toHexString(Double.doubleToRawLongBits(d))+" ("+d+")";
        if(value == null)return "null";
        String str=value.toString();
        return value.getClass().getSimpleName()+"["+str.substring(0,Math.min(70,str.length()))+"]";
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckLogicControl.init();
        Core.files = new arc.mock.MockFiles();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        int programs=0, rejected=0, steps=0, failures=0, oneUlp=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"source.bin"))))){
            while(in.available()>0){
                String src=new String(in.readNBytes(in.readInt()), StandardCharsets.UTF_8);
                programs++;
                int length=in.readInt();
                LExecutor exec=new LExecutor();
                String error=null;
                try{
                    exec.load(LAssembler.assemble(src,true));
                    if(length!=exec.instructions.length)error="length "+length+" vs "+exec.instructions.length;
                }catch(RuntimeException ex){
                    if(length!=-1)error="rejected in JAR "+ex.getClass().getSimpleName();
                    rejected++;
                }
                int n=length<0?0:in.readInt();
                for(int i=0;i<n;i++){
                    steps++;
                    double pc=in.readDouble();
                    Object expected=switch(in.readUnsignedByte()){
                        case 0 -> null;
                        case 1 -> in.readDouble();
                        case 2 -> in.readUTF();
                        default -> throw new IOException("unexpected value kind");
                    };
                    if(error!=null)continue;
                    exec.runOnce();
                    var v=exec.optionalVar("value");
                    Object value=v==null?null:v.isobj?v.objval:v.numval;
                    boolean same=java.util.Objects.equals(expected,value);
                    // Math implementations can round transcendental functions differently.
                    // Require the identical value or its immediate finite neighbour.
                    if(!same && expected instanceof Double a && value instanceof Double b &&
                       (src.startsWith("op log10 ") || src.startsWith("op tan ") || src.startsWith("op atan ")) &&
                       Double.isFinite(a) && Double.isFinite(b) && Math.nextAfter(a,b)==b){
                        oneUlp++;
                        same=true;
                    }
                    if(pc!=exec.counter.numval || !same){
                        error="step "+i+" Rust="+describe(expected)+" pc="+pc+" JAR="+describe(value)+" pc="+exec.counter.numval;
                    }
                }
                if(error!=null && failures++<25)System.err.println("case "+programs+" "+src.substring(0,Math.min(80,src.length()))+" "+error);
            }
        }
        if(failures!=0)throw new AssertionError(failures+" logic source mismatches");
        System.out.printf("OK logic source build=%s programs=%d rejected=%d steps=%d oneUlp=%d%n",Version.buildString(),programs,rejected,steps,oneUlp);
    }
}
