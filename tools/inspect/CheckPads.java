import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.gen.LandingPadLandedCallPacket;
import mindustry.logic.LAccess;
import mindustry.world.blocks.campaign.LandingPad.LandingPadBuild;
import mindustry.world.blocks.campaign.LaunchPad.LaunchPadBuild;
import mindustry.world.blocks.distribution.Router.RouterBuild;

/** Run charging launchers and a separate water-gated landing pad in a custom game. */
public final class CheckPads {
    static int ticks, calls, launches, deliveries;
    static Building place(int p,int id){
        var tile=Vars.world.tile(p);
        tile.setBlock(Vars.content.block(id),Team.sharded,0);
        tile.build.updateProximity();
        return tile.build;
    }

    static void run(DataInputStream in)throws Exception{
        Vars.world.resize(40,40).fill();
        var a=(LaunchPadBuild)place(in.readInt(),426);
        var b=(LaunchPadBuild)place(in.readInt(),427);
        var c=(LandingPadBuild)place(in.readInt(),428);
        var port=(RouterBuild)place(in.readInt(),266);
        var pads=new Building[]{a,b,c};
        c.priority=147;
        var call=new LandingPadLandedCallPacket();
        call.tile=c.tile;
        var out=new ByteArrayOutputStream();
        call.write(Writes.get(new DataOutputStream(out)));
        if(out.size()!=4 || new DataInputStream(new ByteArrayInputStream(out.toByteArray())).readInt()!=c.pos())
            throw new AssertionError("landing packet");
        if(b.acceptLiquid(port,Vars.content.liquid(0)) || c.acceptLiquid(port,Vars.content.liquid(2)) ||
           c.acceptItem(port,Vars.content.item(1)))throw new AssertionError("filter");
        for(int tick=1;tick<=4320;tick++){
            CheckDucts.clock(in);
            TraceTargets.advance(tick);
            CheckDucts.block(port,c,!in.readBoolean());
            for(var t:pads){
                t.enabled=in.readBoolean();
                float power=in.readFloat();
                if(t.power!=null)t.power.status=power;
                if(in.readBoolean())t.applyBoost(1.5f,2f);
            }
            int selected=in.readShort();
            c.config=selected<0?null:Vars.content.item(selected);
            for(int i=1;i<=2;i++){
                var t=pads[i];
                var l=Vars.content.liquid(i==1?2:0);
                float amount=in.readFloat();
                float add=t.acceptLiquid(port,l)?Math.min(amount,t.block.liquidCapacity-t.liquids.get(l)):0f;
                CheckTerrain.equal(t.block+" at "+tick,in.readFloat(),add);
                if(add>0f)t.handleLiquid(port,l,add);
            }
            for(int i=0;i<2;i++){
                var t=(LaunchPadBuild)pads[i];
                var item=Vars.content.item(in.readShort());
                boolean add=tick>=(i==0?1270:700) && t.acceptItem(port,item);
                if(in.readBoolean()!=add)throw new AssertionError("item "+t.block+" tick "+tick);
                if(add)t.handleItem(port,item);
                boolean demand=t.enabled && t.shouldConsume() && (i==0 || t.liquids.get(Vars.content.liquid(2))>0f);
                if(in.readBoolean()!=demand)throw new AssertionError("power "+t.block+" tick "+tick);
            }
            boolean idle=c.arriving==null;
            for(var t:pads){
                int old=t.items.total();
                t.update();
                if(t!=c && old>0 && t.items.empty())launches++;
            }
            boolean called=idle && c.arriving!=null;
            if(called)calls++;
            if(in.readBoolean()!=called)throw new AssertionError("landing RPC at "+tick);
            int sent=port.items.any()?port.items.first().id:-1;
            if(sent>=0 && sent<20)deliveries++;
            if(in.readShort()!=sent)throw new AssertionError("output at "+tick);
            for(var t:pads){
                if(t!=c){
                    CheckTerrain.equal(t.block+" progress at "+tick,in.readFloat(),(float)t.sense(LAccess.progress));
                    TraceTargets.sample(in,t,t.block+" tick="+tick);
                }
                CheckDucts.check(in,t,tick);
            }
            ticks++;
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"pads.bin"))))){
            run(in);
            run(in);
            if(in.read()!=-1)throw new AssertionError("trailing pad data");
        }
        TraceTargets.report(17280,16845);
        System.out.println("OK transit pads build="+Version.buildString()+" ticks="+ticks+" bodies="+(ticks*3)+" launches="+launches+" arrivals="+calls+" delivered="+deliveries);
    }
}
