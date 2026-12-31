import arc.graphics.Colors;
import arc.util.Strings;
import java.util.TreeMap;
import mindustry.logic.LAccess;

/** Headless palette and the ordinal used by TypeIO for each property. */
public final class ExportLogicLiterals {
    public static void main(String[] args){
        if(args.length!=0 && args[0].equals("access")){
            System.out.println("# typeio_id\tname");
            for(var field:LAccess.all)System.out.println(field.ordinal()+"\t"+field.name());
        }else{
            var colors=new TreeMap<String,Long>();
            for(var entry:Colors.getColors()){
                long bits=Double.doubleToRawLongBits(entry.value.toDoubleBits());
                colors.put("%["+entry.key+"]",bits);
                if(!Character.isUpperCase(entry.key.charAt(0)))colors.put("@color"+Strings.capitalize(entry.key),bits);
            }
            System.out.println("# token\trgba_bits");
            colors.forEach((token,bits)->System.out.println(token+"\t"+bits));
        }
    }
}
