import arc.Core;
import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.Tile;
import mindustry.world.blocks.units.UnitCargoLoader.UnitTransportSourceBuild;

/** Compare loader ticks, generated RPCs, Unit.writeSync and native unit records. */
public final class CheckTethers {
    static int scenario, step, packets, bodies, ticks, errors;
    static void fail(String why){
        if(errors++ < 12) System.err.println("cargo case="+scenario+" tick="+step+" "+why);
    }
    static void equal(String field, float reference, float oxide) {
        if(reference != oxide) fail(field+" jar="+reference+" oxide="+oxide);
    }
    static byte[] blob(DataInputStream in) throws IOException {
        int n = in.readUnsignedShort();
        byte[] data = new byte[n];
        in.readFully(data);
        return data;
    }
    static void bytes(String field, byte[] ref, byte[] actual) {
        if(!Arrays.equals(ref,actual))fail(field+" jar="+HexFormat.of().formatHex(ref)
            +" oxide="+HexFormat.of().formatHex(actual));
    }

    static void created(DataInputStream in, UnitTransportSourceBuild b, int id) throws IOException {
        var frame = blob(in);
        var stream = new ByteArrayInputStream(frame);
        var packet = new UnitTetherBlockSpawnedCallPacket();
        if(stream.read() != (Net.getPacketId(packet) & 255))fail("packet id");
        packet.read(new Reads(new DataInputStream(stream)),frame.length-1);
        packet.handled();
        if(stream.available()!=0 || packet.tile!=b.tile || packet.id!=id)fail("packet fields");
        var out=new ByteArrayOutputStream();
        var write=new Writes(new DataOutputStream(out));
        out.write(Net.getPacketId(packet));
        packet.write(write);
        bytes("packet",out.toByteArray(),frame);
        out.reset();
        b.unit.writeSync(write);
        bytes("sync",out.toByteArray(),blob(in));
        out.reset();
        b.unit.write(write);
        bytes("native",out.toByteArray(),blob(in));
        packets++;
    }

    static void run(DataInputStream in) throws IOException {
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var tile=Vars.world.tile(12,12);
        var team=Team.get(in.readUnsignedByte());
        var rules=Vars.state.rules;
        rules.teams.get(team).cheat=in.readBoolean();
        rules.unitCapVariable=false;
        tile.setBlock(Vars.content.block(281),team,0);
        var b=(UnitTransportSourceBuild)tile.build;
        if(in.readBoolean())b.applyBoost(1.625f,3000);
        var liquid=Vars.content.liquid(9);
        int previous=-1;
        for(step=0;step<1200;step++){
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            b.power.status=in.readFloat();
            float offer=in.readFloat();
            b.enabled=in.readBoolean();
            rules.bannedUnits.clear();
            if(in.readBoolean())rules.bannedUnits.add(Vars.content.unit(62));
            rules.unitCap=in.readBoolean()?8:0;
            boolean destroy=in.readBoolean();
            if(destroy && b.unit!=null)b.unit.remove();
            if(offer>0 && b.acceptLiquid(b,liquid))
                b.handleLiquid(b,liquid,Math.min(offer,b.block.liquidCapacity-b.liquids.get(liquid)));
            Unit before=b.unit;
            b.update();
            equal("progress",b.buildProgress,in.readFloat());
            equal("nitrogen",b.liquids.get(liquid),in.readFloat());
            int id=in.readInt();
            if((id>0)!=(b.unit!=null))fail("tether reference");
            byte[] raw=blob(in);
            if(raw.length!=0){
                var out=new ByteArrayOutputStream();
                b.writeAll(new Writes(new DataOutputStream(out)));
                // Each process allocates its own IDs. Check the actual field before mapping.
                byte[] encoded=out.toByteArray();
                var view=java.nio.ByteBuffer.wrap(encoded);
                if(view.getInt(encoded.length-4)!=(b.unit==null?-1:b.unit.id))fail("building reference");
                view.putInt(encoded.length-4,id);
                bytes("building",encoded,raw);
                bodies++;
            }
            if((b.unit!=null && b.unit!=before)!=(id>0 && previous!=id))fail("creation");
            if(id>0 && previous!=id){
                if(b.unit==null)throw new AssertionError("Missing reference unit");
                created(in,b,id);
            }
            previous=id;
            ticks++;
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckPathfinder.init(40,40);
        Vars.collisions=new mindustry.entities.EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.graphics=new arc.mock.MockGraphics();
        Core.camera=new arc.graphics.Camera();
        Groups.resize(-250,-250,1000,1000);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(
                Path.of(args[0],"cargo-tethers.bin"))))){
            for(scenario=0;scenario<10;scenario++)run(in);
            if(in.read()!=-1 || errors!=0)throw new AssertionError("cargo mismatches="+errors);
        }
        System.out.printf("OK tethers build=%s cases=%d ticks=%d bodies=%d packets=%d%n",
            Version.buildString(),scenario,ticks,bodies,packets);
    }
}
