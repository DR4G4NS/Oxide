import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.gen.Building;
import mindustry.world.blocks.distribution.Router.RouterBuild;
import mindustry.world.blocks.storage.Unloader.UnloaderBuild;

public final class CheckUnloader {
    static final int[] materials={0,1,5};
    static int ticks;

    static void run(DataInputStream in,int mode)throws Exception{
        Vars.world.resize(32,32).fill();
        Vars.state.rules.allowCoreUnloaders=true;
        var t=(UnloaderBuild)CheckDucts.place(270,0,0,0);
        var west=CheckDucts.place(mode==1?181:345,2,2,0);
        var east=CheckDucts.place(mode==3?339:mode==0?345:181,0,mode==3?2:1,0);
        Building[] sources={west,east};
        for(var b:sources)for(int item:materials)b.items.set(Vars.content.item(item),in.readInt());
        var north=(RouterBuild)CheckDucts.place(266,1,1,0);
        var south=(RouterBuild)CheckDucts.place(266,3,1,0);
        for(int tick=1;tick<=960;tick++){
            CheckDucts.clock(in);
            t.enabled=in.readBoolean();
            if(in.readBoolean())t.applyBoost(1.5f,2f);
            Vars.state.rules.allowCoreUnloaders=in.readBoolean();
            int filter=in.readShort();
            t.sortItem=filter<0?null:Vars.content.item(filter);
            int mask=in.readUnsignedByte();
            CheckDucts.block(north,t,(mask&1)!=0);
            CheckDucts.block(south,t,(mask&2)!=0);
            if(mode==1 && tick%57==0)sources[(tick/57)%2].items.set(Vars.content.item(5),10);
            t.update();
            String context=" configuration="+mode+" tick="+tick;
            CheckTerrain.equal("timer"+context,in.readFloat(),t.unloadTimer);
            for(var b:new Building[]{north,south}){
                int stored=in.readShort(),actual=b.items.any()?b.items.first().id:-1;
                if(stored!=actual)throw new AssertionError("receiver "+b.tileY()+context+" Oxide="+stored+" JAR="+actual);
            }
            for(var b:sources)for(int item:materials){
                int stored=in.readInt(),actual=b.items.get(Vars.content.item(item));
                if(stored!=actual)throw new AssertionError("provider "+b.tileX()+" item "+item+context+" Oxide="+stored+" JAR="+actual);
            }
            CheckDucts.check(in,t,tick);
            ticks++;
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"unloader.bin"))))){
            for(int mode=0;mode<4;mode++)run(in,mode);
            if(in.read()!=-1)throw new AssertionError("trailing unloader data");
        }
        System.out.println("OK unloader build="+Version.buildString()+" ticks="+ticks);
    }
}
