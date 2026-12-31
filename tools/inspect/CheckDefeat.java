import arc.Core;
import arc.math.Mathf;
import arc.math.Rand;
import arc.util.Time;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.*;
import mindustry.world.blocks.payloads.PayloadConveyor.PayloadConveyorBuild;

/** Check both TeamData core-loss callbacks, including ordered blueprints,
 * packet bodies, random delays and the tick of each delayed removal. */
public final class CheckDefeat {
    static int layout,tick,plans,wallTicks,unitTicks,wallsLost,unitsLost,cargos;
    static final Set<String> errors=new LinkedHashSet<>();
    static void same(String what,long rust,long jar){
        if(rust!=jar && errors.add(layout+" "+what) && errors.size()<40)
            System.err.println("layout="+layout+" tick="+tick+" "+what+" Rust="+rust+" JAR="+jar);
    }
    static void reset(boolean pvp){
        Groups.clear();
        Groups.updatePooling();
        Vars.world.setGenerating(true);
        Time.clear();
        Vars.state=new GameState();
        Vars.state.rules.waves=false;
        Vars.state.rules.pvp=pvp;
        Vars.state.rules.attackMode=true;
        Vars.state.rules.coreDestroyClear=true;
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.enemyCoreBuildRadius=210;
        for(int y=0;y<100;y++)for(int x=0;x<100;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Vars.world.setGenerating(false);
    }

    static void run(DataInputStream in)throws Exception{
        tick=0;
        long seed=in.readLong();
        boolean pvp=in.readBoolean(),survivor=in.readBoolean();
        reset(pvp);
        var team=Team.crux;
        // The surviving core is a prebuilt map building in this world.
        // Insert it ahead of the walls placed during the match.
        if(survivor)Vars.world.tile(63,50).setBlock(Blocks.coreShard,team,0);
        var walls=new Building[40];
        var units=new Unit[12];
        for(int i=0;i<walls.length;i++){
            var tile=Vars.world.tile(in.readInt());
            tile.setBlock(Blocks.copperWall,team,0);
            walls[i]=tile.build;
        }
        for(int i=0;i<units.length;i++){
            var u=UnitTypes.dagger.create(team);
            u.id=in.readInt();
            u.set(446+i*9,712);
            u.add();
            units[i]=u;
        }
        CheckPathfinder.pack();
        Vars.state.teams.updateTeamStats();
        Vars.state.set(GameState.State.playing);
        Time.setInternalTime(1000);
        Time.delta=1;
        Time.time=1000;
        var data=team.data();
        same("walls",40,data.getCount(Blocks.copperWall));
        same("units",12,data.units.size);
        same("remaining",survivor?1:0,team.cores().size);
        Mathf.rand.setSeed(seed);
        if(layout>=12){
            Vars.state.rules.sector=Planets.serpulo.sectors.get(170);
            Vars.world.setGenerating(true);
            Vars.world.tile(1,1).setFloor(Blocks.metalTiles12.asFloor());
            Vars.world.tile(1,1).setOverlay(Blocks.oreCopper);
            Vars.world.tile(1,2).setFloor(Blocks.metalTiles6.asFloor());
            Vars.world.setGenerating(false);
            // This harness loads tiles directly, without the async world
            // loader. Supply the ordinary floor-presence index from them.
            var seen = new boolean[Vars.content.blocks().size];
            for(Tile t:Vars.world.tiles)seen[t.floor().id]=true;
            var field=Vars.indexer.getClass().getDeclaredField("blocksPresent");
            field.setAccessible(true);
            field.set(Vars.indexer,seen);
            Logic.sectorCapture();
            for(int y=1;y<=3;y++){
                var t=Vars.world.tile(1,y);
                same("floor "+y,in.readShort(),t.floor().id);
                same("overlay "+y,in.readShort(),t.overlay().id);
            }
        }else if(pvp)data.destroyToDerelict();
        else data.timeDestroy(38*8,35*8,Vars.state.rules.enemyCoreBuildRadius);
        int n=in.readInt();
        same("plans",n,data.plans.size);
        int[] expected=new int[n];
        for(int i=0;i<n;i++){
            expected[n-1-i]=in.readInt();
            if(i>=data.plans.size)continue;
            var plan=data.plans.get(i);
            same("blueprint",expected[n-1-i],(plan.x<<16)|(plan.y&65535));
            same("block",plan.block.id,Blocks.copperWall.id);
        }
        plans+=data.plans.size;
        var raw=in.readNBytes(in.readInt());
        same("packet",129,raw[0]&255);
        var packet=new SetTeamsCallPacket();
        packet.read(Reads.get(new DataInputStream(new ByteArrayInputStream(raw,1,raw.length-1))),raw.length-1);
        packet.handled();
        same("team",packet.team.id,Team.derelict.id);
        same("order",-1,Arrays.mismatch(packet.positions,expected));
        var bytes=new ByteArrayOutputStream();
        bytes.write(129);
        packet.write(Writes.get(new DataOutputStream(bytes)));
        same("reencoded",-1,Arrays.mismatch(raw,bytes.toByteArray()));
        for(var wall:walls){
            boolean sent=false;
            for(int pos:packet.positions)if(pos==wall.pos())sent=true;
            same("converted",sent?Team.derelict.id:team.id,wall.team.id);
        }
        same("random",in.readLong(),new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong());
        for(tick=0;tick<=360;tick++){
            if(tick>0)Time.update();
            long gone=0;
            int dead=0;
            for(int i=0;i<walls.length;i++)if(walls[i].dead)gone|=1L<<i;
            for(int i=0;i<units.length;i++)if(units[i].dead)dead|=1<<i;
            same("retired buildings",in.readLong(),gone);
            same("retired units",in.readShort(),dead);
            wallTicks+=Long.bitCount(gone);
            unitTicks+=Integer.bitCount(dead);
            if(tick==360){
                wallsLost+=Long.bitCount(gone);
                unitsLost+=Integer.bitCount(dead);
            }
        }
    }
    static int destroyed, deaths, falls, launches;
    static final class Events extends mindustry.net.Net {
        final java.util.List<byte[]> records = new java.util.ArrayList<>();
        Events(){super(null);}
        public boolean active(){return true;}
        public boolean client(){return false;}
        public boolean server(){return true;}
        public void send(Object p, boolean reliable){
            if(!(p instanceof UnitSpawnCallPacket || p instanceof DestroyPayloadCallPacket))return;
            if(reliable)throw new AssertionError("reliable cargo packet "+p);
            var bytes=new ByteArrayOutputStream();
            var packet=(mindustry.net.Packet)p;
            bytes.write(getPacketId(packet));
            packet.write(Writes.get(new DataOutputStream(bytes)));
            records.add(bytes.toByteArray());
            if(p instanceof UnitSpawnCallPacket) launches++;
        }
    }
    static void cargo(DataInputStream in,int n)throws Exception{
        reset(true);
        if(n%16>=8){
            Vars.state.rules.unitCapVariable=false;
            Vars.state.rules.unitCap=0;
        }
        var a=Vars.world.tile(18,18);
        var b=Vars.world.tile(62,72);
        var team=Team.crux;
        a.setBlock(Blocks.payloadConveyor,team,0);
        b.setBlock(Blocks.payloadConveyor,team,0);
        if(n%2!=0)Vars.world.tile(21,18).setBlock(Blocks.copperWall,team,0);
        long seed=in.readLong();
        var raw=in.readNBytes(in.readInt());
        int kind=in.readShort();
        var unit=Vars.content.unit(kind).create(team);
        unit.id=801;
        unit.set(164,144);
        unit.rotation=0;
        ((PayloadConveyorBuild)a.build).item=new UnitPayload(unit);
        ((PayloadConveyorBuild)b.build).item=new BuildPayload(Blocks.copperWall,team);
        CheckPathfinder.pack();
        Vars.state.teams.updateTeamStats();
        Vars.state.set(GameState.State.playing);
        Mathf.rand.setSeed(seed);
        same("destroy payload",44,raw[0]&255);
        var packet=new DestroyPayloadCallPacket();
        packet.read(Reads.get(new DataInputStream(new ByteArrayInputStream(raw,1,raw.length-1))),raw.length-1);
        packet.handled();
        if(packet.build!=a.build)throw new AssertionError("payload owner");
        var bytes=new ByteArrayOutputStream();
        bytes.write(44);
        packet.write(Writes.get(new DataOutputStream(bytes)));
        same("payload reencoded",-1,Arrays.mismatch(raw,bytes.toByteArray()));
        var events=new Events();
        var old=Vars.net;
        Vars.net=events;
        destroyed=0;
        team.data().destroyToDerelict();
        Vars.net=old;
        int count=in.readUnsignedByte();
        same("notifications "+n,count,events.records.size());
        for(int i=0;i<count;i++){
            var record=in.readNBytes(in.readUnsignedShort());
            if(i<events.records.size())same("cargo bytes "+n+" #"+i,-1,Arrays.mismatch(record,events.records.get(i)));
        }
        same("fall "+n,in.readBoolean()?1:0,unit.isAdded()?1:0);
        same("destroyed "+n,in.readInt(),destroyed);
        if(unit.isAdded()) falls++;
        deaths+=destroyed;
        if(a.build.team!=Team.derelict || b.build.team!=Team.derelict || a.build.getPayload()!=null || !unit.dead
            || !(b.build.getPayload() instanceof BuildPayload))throw new AssertionError("lost cargo "+n);
        same("cargo "+n,in.readLong(),new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong());
        cargos++;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        Core.files = new arc.mock.MockFiles();
        CheckPathfinder.init(100,100);
        Vars.collisions=new EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.graphics=new arc.mock.MockGraphics();
        Core.camera=new arc.graphics.Camera();
        Groups.resize(-250,-250,1400,1400);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"defeat-cargo.bin"))))){
            arc.Events.on(mindustry.game.EventType.UnitDestroyEvent.class, e -> {
                if(e.unit.id==801)destroyed++;
            });
            for(int n=0;n<64;n++)cargo(in,n);
            System.out.println("Payload defeat launches="+launches+" falling="+falls+" destroyed="+deaths);
            if(in.read()!=-1)throw new AssertionError("trailing cargo");
        }
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"defeat.bin"))))){
            for(layout=0;layout<12;layout++)run(in);
            Vars.logic = new Logic();
            for(;layout<18;layout++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing core losses");
        }
        CheckCaptureTerrain.check(Path.of(args[0]));
        if(!errors.isEmpty())throw new AssertionError(errors.size()+" divergent properties");
        System.out.println("OK defeat build="+Version.buildString()+" layouts="+layout+" plans="+plans
            +" wallTicks="+wallTicks+" unitTicks="+unitTicks+" wallsLost="+wallsLost+" unitsLost="+unitsLost+" cargos="+cargos);
    }
}
