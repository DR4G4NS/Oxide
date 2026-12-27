import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.payloads.BuildPayload;

/** Decode both entities in each core snapshot, including the pilot reference. */
public final class CheckAvatarCargo {
    static int frames, loaded, walls;

    static void record(DataInputStream in, int kind, int size) throws Exception {
        if(in.readShort()!=kind || in.readInt()!=size)throw new AssertionError("sequence");
        var type=Vars.content.unit(kind);
        float hit=in.readFloat();
        if(in.readShort()!=2)throw new AssertionError("entities");
        var bytes=in.readNBytes(in.readUnsignedShort());
        var frame=new DataInputStream(new ByteArrayInputStream(bytes));
        Groups.clear();
        var unit=type.create(Team.sharded);
        var player=Player.create();
        player.id=1;
        player.team(Team.sharded);
        Groups.player.add(player);
        unit.id=frame.readInt();
        if(unit.id!=2500001 || frame.readUnsignedByte()!=unit.classId())throw new AssertionError("ship");
        Groups.unit.add(unit);
        unit.readSync(Reads.get(frame));
        unit.snapSync();
        if(frame.readInt()!=player.id || frame.readUnsignedByte()!=player.classId())throw new AssertionError("pilot");
        player.readSync(Reads.get(frame));
        player.snapSync();
        if(frame.available()!=0 || in.readInt()!=0xdecaf004)throw new AssertionError("trailing bytes");
        if(unit.type!=type || unit.team!=Team.sharded || !unit.spawnedByCore || unit.health!=type.health
            || unit.x!=80f || unit.y!=80f || unit.rotation!=135f || unit.stack.amount!=7
            || unit.stack.item.id!=0 || player.unit()!=unit || unit.getPlayer()!=player
            || !player.name.equals("payload"))throw new AssertionError(type.name+" player body "+player.unit()+" / "+unit+" x="+unit.x+" rotation="+unit.rotation);
        var hold=(Payloadc)unit;
        if(hold.payloads().size!=size || hold.payloadUsed()!=64f*size || hit!=(type.hittable(unit)?unit.hitSize:0f)
            || type.targetable(unit,Team.crux)!=(size>0))throw new AssertionError(type.name+" size="+size+" hit="+hit);
        for(var payload:hold.payloads()){
            if(!(payload instanceof BuildPayload b) || b.build.block.id!=216 || b.build.team!=Team.sharded || b.build.health!=1f)throw new AssertionError("wall "+payload);
            walls++;
        }
        frames++;
        if(size>0)loaded++;
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Vars.net.setClientConnected();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"avatar-holds.bin"))))){
            for(int kind=58;kind<=60;kind++){
                for(int i=0;i<=4;i++)record(in,kind,i);
                for(int i=3;i>=0;i--)record(in,kind,i);
            }
            if(in.read()!=-1)throw new AssertionError("EOF");
        }
        System.out.println("OK avatar cargo build="+Version.buildString()+" frames="+frames+" loaded="+loaded+" walls="+walls);
    }
}
