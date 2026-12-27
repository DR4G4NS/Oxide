import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Packet;
import mindustry.world.Tile;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;

/** Deliver the TCP replay in order to the actual client handlers. The
 * official client aborts a whole block batch at the first missing tile. */
public final class CheckBuilderReplay {
    static <P extends Packet> P deliver(DataInputStream in,P packet)throws Exception{
        byte[] raw=in.readNBytes(in.readInt());
        var bytes=new ByteArrayInputStream(raw);
        packet.read(Reads.get(new DataInputStream(bytes)),raw.length);
        packet.handled();
        var buf=new ByteArrayOutputStream();
        packet.write(Writes.get(new DataOutputStream(buf)));
        if(bytes.available()!=0||!Arrays.equals(raw,buf.toByteArray()))
            throw new AssertionError("replay "+packet.getClass().getSimpleName());
        packet.handleClient();
        return packet;
    }

    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        Vars.netClient=new NetClient();
        Vars.state.rules.waves=false;
        Vars.state.rules.enemyCoreBuildRadius=0;
        for(int y=0;y<144;y++)for(int x=0;x<144;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var owner=UnitTypes.poly.create(Team.crux);
        owner.set(280,280);
        owner.id=87654;
        owner.add();
        try(var in=new DataInputStream(Files.newInputStream(Path.of(args[0],"replay-builders.bin")))){
            if(deliver(in,new ConstructFinishCallPacket()).builder!=null)
                throw new AssertionError("historical author");
            for(int i=0;i<2;i++)deliver(in,new SetTileCallPacket());
            if(deliver(in,new BeginPlaceCallPacket()).unit!=owner||
               deliver(in,new BeginPlaceCallPacket()).unit!=null||
               deliver(in,new BeginBreakCallPacket()).unit!=owner)
                throw new AssertionError("wrong unit");
            var batch=deliver(in,new BlockSnapshotCallPacket());
            if(batch.amount!=5||in.read()!=-1)throw new AssertionError("replay length");
            // Verify exact consumption too. NetClient catches read failures.
            try(var rest=new DataInputStream(new ByteArrayInputStream(batch.data))){
                for(int i=0;i<batch.amount;i++){
                    var tile=Vars.world.tile(rest.readInt());
                    if(tile.block().id!=rest.readShort()||!(tile.build instanceof ConstructBuild b)
                        ||b.team!=Team.crux||b.current!=Blocks.copperWallLarge
                        ||b.progress!=(tile.x==40?0.5f:(tile.x-40)/32f))
                        throw new AssertionError("site "+tile+" "+tile.build);
                    b.readSync(Reads.get(rest),b.version());
                }
                if(rest.read()!=-1)throw new AssertionError("trailing snapshot data");
            }
        }
        System.out.println("OK builder replay build="+Version.buildString()+" packets=7 sites=5");
    }
}
