import arc.Core;
import arc.math.geom.Vec2;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.ai.BaseRegistry;
import mindustry.core.Version;
import mindustry.game.Schematics;
import mindustry.io.TypeIO;

/** Verify designs used by BaseBuilderAI and sector generation, including the
 * ordered tile sequence and transformed configuration objects. */
public final class CheckBaseParts {
    static int parts, tiles, errors;
    static String key;
    static void compare(String field, double rust, double jar) {
        if(rust!=jar && ++errors<=12) System.out.println(key+" "+field+" rust="+rust+" jar="+jar);
    }
    static void group(DataInputStream in)throws Exception {
        var id=in.readShort();
        var expected=id==-1 ? Vars.bases.parts : id==-2 ? Vars.bases.cores :
            id < -2 ? Vars.bases.forResource(Vars.content.liquid(-id-3)) : Vars.bases.forResource(Vars.content.item(id));
        int count=in.readInt();
        if(count!=expected.size)throw new AssertionError("item="+id+" count="+count+" JAR="+expected.size);
        for(int i=0;i<count;i++){
            key="resource="+id+" part="+i;
            var part=expected.get(i);
            var source=part.schematic;
            compare("tier",in.readFloat(),part.tier);
            var axis=new Vec2(source.width/2,source.height/2);
            for(int turn=-2;turn<=2;turn++){
                key="resource="+id+" part="+i+" turn="+turn;
                var pivot=new Vec2(part.centerX,part.centerY).rotateAround(axis,90*turn);
                var shape=Schematics.rotate(source,turn);
                compare("width",in.readShort(),shape.width);
                compare("height",in.readShort(),shape.height);
                compare("cx",in.readShort(),(int)pivot.x);
                compare("cy",in.readShort(),(int)pivot.y);
                int n=in.readInt();
                if(n!=shape.tiles.size)throw new AssertionError(key+" tiles="+n+" JAR="+shape.tiles.size);
                for(var t:shape.tiles){
                    compare("block",in.readShort(),t.block.id);
                    compare("x",in.readShort(),t.x);
                    compare("y",in.readShort(),t.y);
                    compare("dir",in.readShort(),t.rotation);
                    var bytes=new ByteArrayOutputStream();
                    TypeIO.writeObject(Writes.get(new DataOutputStream(bytes)),t.config);
                    if(!Arrays.equals(in.readNBytes(in.readInt()),bytes.toByteArray()))compare("config "+t.block.name,0,1);
                    tiles++;
                }
            }
            parts++;
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(48,48);
        Core.files=new arc.mock.MockFiles();
        Vars.bases=new BaseRegistry();
        Vars.bases.load();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"base-registry.bin"))))){
            while(in.available()>0)group(in);
        }
        int expected=Vars.bases.parts.size+Vars.bases.cores.size;
        for(var liquid:Vars.content.liquids())expected+=Vars.bases.forResource(liquid).size;
        for(var item:Vars.content.items())expected+=Vars.bases.forResource(item).size;
        if(errors>0 || expected!=parts || tiles==0)throw new AssertionError("base registry errors="+errors+" parts="+parts);
        System.out.println("OK base designs build="+Version.buildString()+" parts="+parts+" tiles="+tiles);
    }
}
