import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.game.Team;
import mindustry.world.blocks.ConstructBlock;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;

final class CheckSiteVersions {
    static byte[] bytes(DataInputStream in)throws IOException{
        int n=in.readUnsignedShort();
        byte[] bytes=in.readNBytes(n);
        if(bytes.length!=n)throw new EOFException();
        return bytes;
    }

    static void compare(Path dir)throws IOException{
        var tile=Vars.world.tile(44,104);
        int[] errors={0,0};
        int records=0,missing=0,empty=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("site-versions.bin"))))){
            for(;records<1596;records++){
                byte revision=in.readByte();
                int size=in.readUnsignedByte();
                tile.setAir();
                tile.setBlock(ConstructBlock.get(size),Team.sharded,0);
                var site=(ConstructBuild)tile.build;
                var saved=new DataInputStream(new ByteArrayInputStream(bytes(in)));
                site.read(Reads.get(saved),revision);
                if(saved.read()!=-1 || site.current.size!=size)throw new AssertionError("construction version "+revision+" record "+records);
                var out=new ByteArrayOutputStream();
                site.write(Writes.get(new DataOutputStream(out)));
                byte[] expected=out.toByteArray();
                if(expected[8]<0){
                    missing++;
                    if(site.current.id==221){
                        var worker=mindustry.content.UnitTypes.alpha.create(Team.sharded);
                        site.construct(worker,null,0.1f,null);
                        site.deconstruct(worker,null,0.2f);
                        if(site.progress!=0.625f)throw new AssertionError("uninitialized construction advanced");
                    }
                }
                if(expected[8]==0)empty++;
                for(String channel:new String[]{"save","sync"}){
                    byte[] rust=bytes(in);
                    int offset=Arrays.mismatch(rust,expected);
                    if(offset>=0 && ++errors[revision]<=4)
                        System.err.println("revision "+revision+" "+channel+" "+site.current+" byte "+offset+
                            " Rust="+Arrays.toString(rust)+" JAR="+Arrays.toString(expected));
                }
            }
            if(in.read()!=-1 || missing!=532 || empty!=84 || errors[0]+errors[1]!=0)
                throw new AssertionError("construction rows "+records+" null="+missing+" empty="+empty+" mismatches="+Arrays.toString(errors));
        }
        tile.setAir();
        System.out.println("Construction revisions=2 records="+records+" null="+missing+" empty="+empty);
    }
}
