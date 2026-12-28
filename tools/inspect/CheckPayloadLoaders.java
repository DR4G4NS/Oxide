import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.world.blocks.payloads.BuildPayload;
import mindustry.world.blocks.payloads.PayloadLoader.PayloadLoaderBuild;

/** Exercise the two live material handlers with every storage family. */
public final class CheckPayloadLoaders{
    static int ticks,admissions;
    static PayloadLoaderBuild place(int id,int rotation){
        Vars.world.resize(32,32).fill();
        var tile=Vars.world.tile(16,16);
        tile.setBlock(Vars.content.block(id),Team.sharded,rotation);
        tile.build.updateProximity();
        return (PayloadLoaderBuild)tile.build;
    }
    static void run(DataInputStream in,int id)throws Exception{
        var inner=Vars.content.block(in.readShort());
        var loader=place(id,in.readUnsignedByte());
        int outlet=in.readShort();
        var production=new TraceProduction();
        var side=Vars.world.tile(16+2*arc.math.geom.Geometry.d4x((loader.rotation+1)%4),
                                 16+2*arc.math.geom.Geometry.d4y((loader.rotation+1)%4));
        if(outlet>=0){
            side.setBlock(Vars.content.block(289), Team.sharded, 0);
            side.build.enabled=false;
            side.build.updateProximity();
            loader.updateProximity();
        }
        var cargo=new BuildPayload(inner,Team.sharded);
        var b=cargo.build;
        if(inner.consPower!=null&&inner.consPower.buffered){
            b.power.status=id==408?0.875f:0.125f;
        }else if(inner.hasItems){
            var slot=id==408?loader.items:b.items;
            slot.add(Vars.content.item(9),45);
            slot.add(Vars.content.item(3),39);
            if(id==408)b.items.add(Vars.content.item(3),inner.itemCapacity-31);
        }else if(inner.hasLiquids){
            var liquid=Vars.content.liquid(Math.max(0,outlet));
            (id==408?loader.liquids:b.liquids).add(liquid,83f);
            if(id==408)b.liquids.add(liquid,inner.liquidCapacity-65f);
        }
        var source=new BuildPayload(Vars.content.block(216),Team.sharded).build;
        source.set(120f,112f);
        Time.clear();Time.time=240;Time.setInternalTime(240);
        if(!loader.acceptPayload(source,cargo))throw new AssertionError("rejected container "+inner);
        loader.handlePayload(source,cargo);
        for(int tick=1;tick<=600;tick++){
            CheckDucts.clock(in);
            loader.power.status=in.readFloat();
            loader.enabled=in.readBoolean();
            if(in.readBoolean())loader.applyBoost(1.5f,2f);
            if(outlet>=0 && tick%117==0)side.build.liquids.remove(Vars.content.liquid(outlet),8);
            loader.update();
            var label=" "+loader.block+" "+inner+" tick="+tick;
            if(loader.shouldExport()!=in.readBoolean())throw new AssertionError("export"+label);
            CheckTerrain.equal("energy output"+label,in.readFloat(),loader.getPowerProduction());
            CheckTerrain.equal("demand"+label,in.readFloat(),loader.shouldConsumePower?loader.block.consPower.requestedPower(loader):0f);
            CheckDucts.check(in,loader,tick);
            if(outlet>=0){
                CheckTerrain.equal("received"+label,in.readFloat(),side.build.liquids.get(Vars.content.liquid(outlet)));
                CheckDucts.check(in,side.build,tick);
            }
            production.compare(in,label);
            ticks++;
        }
    }
    static void contents(DataInputStream in) throws Exception {
        int holder = in.readShort(), tank = in.readShort(), mode = in.readUnsignedByte();
        var production = new TraceProduction();
        var team = mode == 1 ? Team.crux : Team.sharded;
        Vars.state.rules.unitPayloadUpdate = mode != 4;
        var cargo = new BuildPayload(Vars.content.block(tank), team);
        cargo.build.enabled = mode != 3;
        cargo.build.liquids.add(Vars.content.liquid(2), mode == 2 ? .0001f : 7f);
        if (holder == 0) {
            cargo.update(Vars.content.unit(24).create(team), null);
        } else {
            Vars.world.resize(32, 32).fill();
            var tile = Vars.world.tile(16, 16);
            tile.setBlock(Vars.content.block(holder), team, 0);
            var build = tile.build;
            build.updateProximity();
            build.enabled = mode != 5;
            var source = new BuildPayload(Vars.content.block(216), team).build;
            source.set(120f, 112f);
            build.handlePayload(source, cargo);
            build.update();
        }
        production.compare(in, "holder=" + holder + " tank=" + tank + " mode=" + mode);
    }
    public static void main(String[] args)throws Exception{
        Version.init();CheckTerrain.init();
        Vars.emptyTile=Vars.world.tile(0,0);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"payload-loaders.bin"))))){
            for(int id:new int[]{408,409}){
                var loader=place(id,0);
                for(var b:Vars.content.blocks()){
                    if(!b.hasBuilding())continue;
                    var item=new BuildPayload(b,Team.sharded);
                    if(in.readBoolean()!=loader.acceptPayload(loader,item))throw new AssertionError("admission "+loader.block+" "+b);
                    admissions++;
                }
                for(int i=0;i<12;i++)run(in,id);
            }
            for(int i=0;i<4;i++)run(in,409);
            for(int i=0;i<96;i++)contents(in);
            TraceProduction.report();
            if(in.read()!=-1)throw new AssertionError("trailing loader data");
        }
        System.out.println("OK payload loaders build="+Version.buildString()+" ticks="+ticks+" admissions="+admissions+" contents=96");
    }
}
