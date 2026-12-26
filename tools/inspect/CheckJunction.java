import arc.math.geom.Geometry;
import arc.util.Time;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.world.blocks.distribution.Junction.JunctionBuild;

/** A single crossing, four independent streams and alternating blocked exits. */
public final class CheckJunction {
    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        var center=Vars.world.tile(16,16);
        center.setBlock(Vars.content.block(261),Team.sharded,0);
        var t=(JunctionBuild)center.build;
        var ports=new Building[4];
        for(int i=0;i<4;i++){
            var side=Vars.world.tile(16+Geometry.d4x(i),16+Geometry.d4y(i));
            side.setBlock(Vars.content.block(413),Team.sharded,0);
            ports[i]=side.build;
        }
        int accepted=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"junction.bin"))))){
            for(int tick=1;tick<=960;tick++){
                Time.time=in.readFloat();
                Time.setInternalTime(Time.time);
                t.enabled=in.readBoolean();
                if(in.readBoolean())t.applyBoost(1.75f,2);
                int mask=in.readUnsignedByte();
                for(int i=0;i<4;i++){
                    ports[i].enabled=(mask & (16<<i))!=0;
                    var item=Vars.content.item((tick+3*i)%22);
                    var src=ports[(i+2)%4];
                    boolean ok=t.acceptItem(src,item);
                    if(ok!=((mask & (1<<i))!=0))throw new AssertionError("admission "+tick+" "+i);
                    if(ok){
                        accepted++;
                        t.handleItem(src,item);
                    }
                }
                t.update();
                var expected=in.readNBytes(in.readInt());
                var out=new ByteArrayOutputStream();
                t.writeSync(Writes.get(new DataOutputStream(out)));
                int mismatch=Arrays.mismatch(expected,out.toByteArray());
                if(mismatch>=0)throw new AssertionError("different byte "+mismatch+" at tick "+tick);
                if(tick%120==0) {
                    var source=new DataInputStream(new ByteArrayInputStream(expected));
                    if(tick%240==0)t.readSync(Reads.get(source),t.version());
                    else t.readAll(Reads.get(source),t.version());
                    if(source.available()!=0)throw new AssertionError("junction trailing bytes");
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing fixture");
        }
        System.out.println("OK junction build="+Version.buildString()+" ticks=960 reloads=8 accepted="+accepted);
    }
}
