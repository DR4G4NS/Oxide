import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.world.blocks.distribution.Duct.DuctBuild;
import mindustry.world.blocks.distribution.DirectionalUnloader.DirectionalUnloaderBuild;
import mindustry.world.blocks.distribution.StackConveyor.StackConveyorBuild;

/** Read nonempty transport blocks from both an MSAV and a snapshot. */
public final class CheckDistribution {
    static void check(int id,int count,byte[] body,boolean save,byte revision)throws Exception {
        var kind=Vars.content.block(id);
        var t=kind.newBuilding().create(kind,Team.sharded);
        t.tile=Vars.world.tile(16,16);
        t.set(128,128);
        var stream=new DataInputStream(new ByteArrayInputStream(body));
        if(save)t.readAll(Reads.get(stream),revision);
        else t.readSync(Reads.get(stream),t.version());
        if(stream.available()!=0 || revision!=t.version())throw new AssertionError(kind+" trailing bytes or revision");
        var item=Vars.content.item(3);
        if(count>0 && (t.items.get(item)!=count || t.items.total()!=count))throw new AssertionError(kind+" inventory");
        if(t instanceof StackConveyorBuild belt && (belt.link!=((9<<16)|16) || belt.cooldown!=0.625f))
            throw new AssertionError("lost stack state");
        if(t instanceof mindustry.world.blocks.distribution.MassDriver.MassDriverBuild driver &&
            (driver.link!=((9<<16)|16) || driver.rotation!=175.25f || driver.state.ordinal()!=2))
            throw new AssertionError("lost driver link, rotation or state");
        if(t instanceof DuctBuild duct && (duct.recDir!=3 || duct.current!=item))
            throw new AssertionError("lost duct input");
        if(t instanceof DirectionalUnloaderBuild unloader && unloader.offset!=17)
            throw new AssertionError("lost unloader offset");
        switch(id){
            case 264,265,270,274,278,280,282,412 -> {
                if(t.config()!=item) throw new AssertionError(kind+" filter "+t.config());
            }
            case 414 -> {if(t.config()!=Vars.content.liquid(3))throw new AssertionError("liquid source");}
        }
        if(id==281 && t.getClass().getField("readUnitId").getInt(t)!=1200033)throw new AssertionError("cargo tether");
        if(id==282 && !t.getClass().getField("stale").getBoolean(t))throw new AssertionError("stale flag");
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        int frames=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"distribution.bin"))))){
            for(int i=0;i<22;i++){
                int id=in.readShort(),count=in.readInt();
                byte[] sync=in.readNBytes(in.readInt());
                byte[] save=in.readNBytes(in.readInt());
                check(id,count,sync,false,save[0]);
                check(id,count,Arrays.copyOfRange(save,1,save.length),true,save[0]);
                frames+=2;
            }
            if(in.read()!=-1)throw new AssertionError("trailing distribution fixture");
        }
        System.out.println("OK distribution build="+Version.buildString()+" frames="+frames);
    }
}
