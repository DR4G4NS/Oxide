import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.gen.Building;
import mindustry.content.Items;
import mindustry.world.blocks.distribution.DirectionalUnloader.DirectionalUnloaderBuild;
import mindustry.world.blocks.distribution.Router.RouterBuild;
import mindustry.world.blocks.storage.Unloader.UnloaderBuild;

public final class CheckUnloader {
    static final int[] materials={0,1,5};
    static int ticks, campaign, taken;

    static void run(DataInputStream in,int mode)throws Exception{
        Vars.state.teams=new mindustry.game.Teams();
        Vars.state.rules.sector=null;
        Vars.world.resize(32,32).fill();
        boolean direct=mode==3 || mode==4;
        boolean linked=mode==5;
        Vars.state.rules.allowCoreUnloaders=true;
        var t=(UnloaderBuild)CheckDucts.place(270,0,0,0);
        var west=CheckDucts.place(mode==1?181:345,2,2,0);
        var east=CheckDucts.place(direct?339:mode==0?345:181,0,direct?2:1,0);
        if(linked){
            var core=CheckDucts.place(339,2,4,0);
            if(core.items!=west.items)throw new AssertionError("unlinked storage");
        }
        Building[] sources={west,east};
        for(var b:sources)for(int item:materials)b.items.set(Vars.content.item(item),in.readInt());
        var north=(RouterBuild)CheckDucts.place(266,1,1,0);
        var south=(RouterBuild)CheckDucts.place(266,3,1,0);
        var deltas=mode<4?null:new CheckCampaign.Deltas(CheckCampaign.sector("serpulo-170"));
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
            if(deltas!=null){
                for(int id:materials){
                    var item=Vars.content.item(id);
                    deltas.compare(in,item,context);
                    if(tick==960)taken-=deltas.core(item);
                }
                campaign++;
            }
            CheckDucts.check(in,t,tick);
            ticks++;
        }
    }

    static int permissions(Path dir)throws Exception{
        int sent=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("unloader-rules.bin"))))){
            for(int block:new int[]{270,278})for(boolean linked:new boolean[]{false,true}){
                Vars.state.teams=new mindustry.game.Teams();
                Vars.state.rules.sector=null;
                Vars.state.rules.allowCoreUnloaders=false;
                Vars.world.resize(32,32).fill();
                var t=CheckDucts.place(block,0,0,0);
                var west=CheckDucts.place(linked?345:339,2,2,0);
                if(linked && CheckDucts.place(339,2,4,0).items!=west.items)
                    throw new AssertionError("unlinked storage");
                var receiver=CheckDucts.place(266,0,1,0);
                if(t instanceof UnloaderBuild u)u.sortItem=Items.copper;
                else ((DirectionalUnloaderBuild)t).unloadItem=Items.copper;
                west.items.set(Items.copper,300);
                var delta=new CheckCampaign.Deltas(CheckCampaign.sector("serpulo-170"));
                for(int tick=1;tick<=480;tick++){
                    Vars.state.rules.allowCoreUnloaders=in.readBoolean();
                    switch(tick){
                        case 100,270,390 -> CheckDucts.place(216,1,1,0);
                        case 200,320 -> {
                            var wall=Vars.world.tile(16,17);
                            wall.build.removeFromProximity();
                            wall.setAir();
                        }
                    }
                    arc.util.Time.delta=1;
                    arc.util.Time.time++;
                    arc.util.Time.setInternalTime(arc.util.Time.time);
                    CheckDucts.block((RouterBuild)receiver,t,true);
                    t.update();
                    var context="id="+block+" linked="+linked+" tick="+tick;
                    float timer=t instanceof UnloaderBuild u?u.unloadTimer:((DirectionalUnloaderBuild)t).unloadTimer;
                    CheckTerrain.equal(context+" timer",in.readFloat(),timer);
                    CheckLogicControl.equal(context+" received",in.readInt(),receiver.items.get(Items.copper));
                    CheckLogicControl.equal(context+" core",in.readInt(),west.items.get(Items.copper));
                    delta.compare(in,Items.copper,context);
                    CheckDucts.check(in,t,tick);
                    sent+=receiver.items.get(Items.copper);
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing permissions");
        }
        return sent;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"unloader.bin"))))){
            for(int mode=0;mode<6;mode++)run(in,mode);
            if(in.read()!=-1)throw new AssertionError("trailing unloader data");
        }
        System.out.println("OK unloader build="+Version.buildString()+" ticks="+ticks+" campaign="+campaign+" taken="+taken+
            " permissions=1920 sent="+permissions(Path.of(args[0])));
    }
}
