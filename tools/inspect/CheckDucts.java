import arc.math.geom.Geometry;
import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.world.blocks.distribution.DirectionalUnloader.DirectionalUnloaderBuild;
import mindustry.world.blocks.distribution.Duct.DuctBuild;
import mindustry.world.blocks.distribution.DuctBridge.DuctBridgeBuild;
import mindustry.world.blocks.distribution.DuctRouter.DuctRouterBuild;
import mindustry.world.blocks.distribution.OverflowDuct.OverflowDuctBuild;
import mindustry.world.blocks.distribution.Router.RouterBuild;

public final class CheckDucts {
    static Building place(int id,int dir,int distance,int rotation){
        var tile=Vars.world.tile(16+Geometry.d4x(dir)*distance,16+Geometry.d4y(dir)*distance);
        tile.setBlock(Vars.content.block(id),Team.sharded,rotation);
        tile.build.updateProximity();
        return tile.build;
    }

    static void clock(DataInputStream in)throws IOException{
        Time.delta=in.readFloat();
        Time.time+=Time.delta;
        Time.setInternalTime(Time.time);
    }

    static void check(DataInputStream in,Building t,int tick)throws IOException{
        var rust=in.readNBytes(in.readInt());
        var out=new ByteArrayOutputStream();
        t.writeSync(Writes.get(new DataOutputStream(out)));
        var jar=out.toByteArray();
        if(!Arrays.equals(rust,jar)){
            var hex=HexFormat.of();
            throw new AssertionError("body "+t.block+" tick "+tick+" rotation "+t.rotation+" Oxide="+hex.formatHex(rust)+" JAR="+hex.formatHex(jar));
        }
    }

    static void block(RouterBuild q, Building source,boolean open){
        if(q.items.any())q.removeStack(q.items.first(),1);
        if(!open)q.handleItem(source,Vars.content.item(20));
    }

    static void ports(DataInputStream in,int id,int rotation)throws Exception{
        Vars.world.resize(32,32).fill();
        var t=place(id,0,0,rotation);
        RouterBuild[] ports=new RouterBuild[4];
        for(int i=0;i<4;i++)ports[i]=(RouterBuild)place(266,i,1,0);
        for(int tick=1;tick<=960;tick++){
            clock(in);
            float power=in.readFloat();
            boolean enabled=in.readBoolean(),boost=in.readBoolean(),filter=in.readBoolean();
            int dir=in.readUnsignedByte();
            var item=Vars.content.item(in.readShort());
            int mask=in.readUnsignedByte();
            for(int i=0;i<4;i++)block(ports[i],t,(mask&(1<<i))!=0);
            boolean ok=t.acceptItem(ports[dir],item);
            if(in.readBoolean()!=ok)throw new AssertionError("admission "+t.block+" "+rotation+" tick "+tick);
            if(ok)t.handleItem(ports[dir],item);
            t.enabled=enabled;
            if(t.power!=null)t.power.status=power;
            if(boost)t.applyBoost(1.5f,2f);
            if(t instanceof DuctRouterBuild router)router.sortItem=filter?Vars.content.item(1):null;
            t.update();
            int sent=0;
            for(int i=0;i<4;i++)if(ports[i].items.any() && ports[i].items.first().id<2)sent|=1<<i;
            int expected=in.readUnsignedByte();
            if(sent!=expected)throw new AssertionError("output "+t.block+" rotation "+rotation+" tick "+tick+" Oxide="+expected+" JAR="+sent);
            float progress=t instanceof DuctBuild d?d.progress:t instanceof DuctRouterBuild r?r.progress:((OverflowDuctBuild)t).progress;
            CheckTerrain.equal("progress "+t.block+" "+rotation+" tick "+tick,in.readFloat(),progress);
            check(in,t,tick);
        }
    }

    static void bridges(DataInputStream in,int id,int rotation)throws Exception{
        Vars.world.resize(32,32).fill();
        var a=place(id,0,0,rotation);
        var b=place(id,rotation,4,rotation);
        var f=place(266,rotation,-1,0);
        for(int tick=1;tick<=960;tick++){
            clock(in);
            a.enabled=in.readBoolean();
            boolean drain=in.readBoolean();
            if(in.readBoolean())a.applyBoost(1.5f,2f);
            if(id==277){
                if(drain)b.items.remove(Vars.content.item(tick/3%4),1);
                var item=Vars.content.item(tick%4);
                boolean ok=a.acceptItem(f,item);
                if(ok!=in.readBoolean())throw new AssertionError("bridge admission "+rotation+" tick "+tick);
                if(ok)a.handleItem(f,item);
            }else{
                var liquid=Vars.content.liquid(0);
                if(drain)b.liquids.remove(liquid,3.75f);
                float amount=a.acceptLiquid(f,liquid)?Math.min(6.25f,a.block.liquidCapacity-a.liquids.get(liquid)):0;
                CheckTerrain.equal("liquid "+rotation+" tick "+tick,in.readFloat(),amount);
                if(amount>0)a.handleLiquid(f,liquid,amount);
            }
            if(rotation<2){a.update();b.update();}else{b.update();a.update();}
            if(a instanceof DuctBridgeBuild d)CheckTerrain.equal("bridge progress "+rotation+" tick "+tick,in.readFloat(),d.progress);
            check(in,a,tick);
            check(in,b,tick);
        }
    }

    static void unloader(DataInputStream in)throws Exception{
        Vars.world.resize(32,32).fill();
        var t=(DirectionalUnloaderBuild)place(278,0,0,0);
        var back=place(347,2,2,0);
        var to=(RouterBuild)place(266,0,1,0);
        for(int i:new int[]{1,5,17})back.items.add(Vars.content.item(i),160);
        for(int tick=1;tick<=960;tick++){
            clock(in);
            t.enabled=in.readBoolean();
            block(to,t,in.readBoolean());
            t.unloadItem=in.readBoolean()?Vars.content.item(5):null;
            t.update();
            int sent=to.items.empty()?-1:to.items.first().id;
            int expected=in.readShort();
            if(sent!=expected || back.items.total()!=in.readInt())throw new AssertionError("unloader tick "+tick+" Oxide="+expected+" JAR="+sent);
            check(in,t,tick);
        }
    }

    public static void main(String[] args) throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"ducts.bin"))))){
            for(int rot=0;rot<4;rot++){
                for(int id:new int[]{272,273,274,275,276,280})ports(in,id,rot);
                for(int id:new int[]{277,298})bridges(in,id,rot);
            }
            unloader(in);
            if(in.read()!=-1)throw new AssertionError("trailing fixture");
        }
        System.out.println("OK ducts build="+Version.buildString()+" ticks=31680 bodies=39360");
    }
}
