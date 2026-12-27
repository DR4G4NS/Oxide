import arc.Core;
import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.ai.types.AssemblerAI;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.units.UnitAssembler.UnitAssemblerBuild;

/** Exercise the generated drone entity before the building group, as in Groups.update. */
public final class CheckAssemblyFlight {
    static int scenario, step, errors, ticks, units, placed, spawned, snapshots, interrupted, lost;
    static final Set<String> seen=new HashSet<>();
    static void fail(String field, String detail) {
        errors++;
        if(seen.add(scenario+"/"+field) && seen.size()<=52)
            System.err.println("assembly "+scenario+" tick="+step+" "+field+" "+detail);
    }
    static void eq(String name, float jar, float oxide) {
        if(jar!=oxide)fail(name,"jar="+jar+" oxide="+oxide);
    }
    static void check(DataInputStream in, String label, ByteArrayOutputStream buffer) throws IOException {
        byte[] oxide=new byte[in.readUnsignedShort()];
        in.readFully(oxide);
        byte[] jar=buffer.toByteArray();
        int i=Arrays.mismatch(jar,oxide);
        if(i!=-1)fail(label,"byte "+i+" jar="+HexFormat.of().formatHex(jar)+" oxide="+HexFormat.of().formatHex(oxide));
        buffer.reset();
    }
    static void run(DataInputStream in)throws IOException {
        Groups.clear();
        Time.clear();
        Time.time=0;
        Time.delta=1;
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var team=Team.get(in.readUnsignedByte());
        var tile=Vars.world.tile(20,20);
        tile.setBlock(Vars.content.block(in.readUnsignedShort()),team,in.readUnsignedByte());
        var b=(UnitAssemblerBuild)tile.build;
        var ids=new IdentityHashMap<Unit,Integer>();
        var bytes=new ByteArrayOutputStream();
        var output=new Writes(new DataOutputStream(bytes));
        for(step=0;step<2160;step++) {
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            Vars.state.rules.unitBuildSpeedMultiplier=in.readFloat();
            b.power.status=in.readFloat();
            b.enabled=in.readBoolean();
            int drop=in.readByte();
            if(drop>=0){
                b.units.get(drop).remove();
                lost++;
            }
            float impulse=in.readFloat();
            if(impulse!=0f)b.units.first().vel.add(impulse,-2f*impulse);
            for(var u:b.units)if(u.isAdded()){
                // Wobble uses id % 10. Match the external ID during motion
                // and restore the local ID before group maintenance.
                int originalId=u.id;
                u.id=ids.get(u);
                u.update();
                u.id=originalId;
            }
            b.update();
            int count=in.readUnsignedByte();
            if(count!=b.units.size)throw new IOException("case "+scenario+" tick "+step+": jar="+b.units.size+" oxide="+count);
            eq("construction",b.droneProgress,in.readFloat());
            int ready=b.units.count(u->((AssemblerAI)u.controller()).inPosition());
            eq("positioned",ready/4f,in.readFloat());
            placed+=ready;
            if(!b.enabled && count>0)interrupted++;
            int created=in.readInt();
            boolean matched=false;
            int[] original=new int[count];
            for(int i=0;i<count;i++){
                Unit u=b.units.get(i);
                int id=in.readInt();
                original[i]=u.id;
                var previous=ids.putIfAbsent(u,id);
                if(previous==null){
                    if(matched || created!=id)fail("creation","id="+id);
                    matched=true;
                    spawned++;
                }else if(previous!=id)fail("order","slot="+i);
                eq("x",u.x,in.readFloat());
                eq("y",u.y,in.readFloat());
                eq("vx",u.vel.x,in.readFloat());
                eq("vy",u.vel.y,in.readFloat());
                eq("rotation",u.rotation,in.readFloat());
                eq("elevation",u.elevation,in.readFloat());
                units++;
            }
            if(matched!=(created>=0))fail("packet","wrong tick");
            if(created>=0){
                var packet=new AssemblerDroneSpawnedCallPacket();
                packet.tile=tile;
                packet.id=created;
                output.b(9);
                packet.write(output);
                check(in,"spawn",bytes);
            }
            if(in.readBoolean()){
                // Replace only live IDs for serialization. Restore the entity group before ticking.
                for(Unit u:b.units)u.id=ids.get(u);
                b.writeAll(output);
                check(in,"building",bytes);
                for(int i=0;i<count;i++){
                    var u=b.units.get(i);
                    u.id=original[i];
                    u.writeSync(output);
                    check(in,"sync",bytes);
                    u.write(output);
                    check(in,"save",bytes);
                }
                snapshots++;
            }
            ticks++;
        }
    }
    public static void main(String[] args)throws Exception {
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
                Path.of(args[0],"assembly-flight.bin"))))){
            for(scenario=0;scenario<12;scenario++)run(in);
            if(in.read()!=-1)throw new IOException("trailing assembly data");
        }
        if(errors>0 || lost!=12 || spawned!=60 || placed<30000 || interrupted<300 || snapshots<500)
            throw new AssertionError("assembly errors="+errors+" lost="+lost+" created="+spawned+" placed="+placed+" disabled="+interrupted+" snapshots="+snapshots);
        System.out.println("OK assembly build="+Version.buildString()+" cases="+scenario+" ticks="+ticks+
            " units="+units+" placed="+placed+" spawns="+spawned+" lost="+lost+" disabled="+interrupted+" snapshots="+snapshots);
    }
}
