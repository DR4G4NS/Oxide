import arc.util.io.Reads;
import arc.util.io.Writes;
import mindustry.Vars;
import mindustry.ctype.Content;
import mindustry.core.GameState;
import mindustry.world.Tile;
import mindustry.world.blocks.distribution.ItemBridge.ItemBridgeBuild;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;
import mindustry.world.blocks.logic.MemoryBlock.MemoryBuild;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.game.Schematics;
import mindustry.io.TypeIO;

/** Decode the old integer version of every vanilla configuration with the pinned JAR. */
final class CheckSchematic {
    static void linked(Path dir) throws Exception {
        Vars.logicVars = new mindustry.logic.GlobalVars();
        Vars.logicVars.init();
        try(var in = new DataInputStream(Files.newInputStream(dir.resolve("linked-launch.bin")))) {
            var design = Schematics.read(new ByteArrayInputStream(in.readNBytes(in.readInt())));
            for(int sample=0; sample<2; sample++) {
                Vars.state = new GameState();
                Vars.state.set(GameState.State.playing);
                Vars.indexer = new mindustry.ai.BlockIndexer();
                for(int y=0; y<40; y++) for(int x=0; x<40; x++) Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
                int x=in.readInt(), y=in.readInt();
                Schematics.placeLoadout(design,x,y);
                for(int offset : new int[]{-4,4}) {
                    var filter = (Content)Vars.world.tile(x+offset,y+2).build.config();
                    if(filter==null || in.readByte()!=filter.getContentType().ordinal() || in.readShort()!=filter.id)
                        throw new AssertionError("payload filter "+filter);
                }
                var bridge = (ItemBridgeBuild)Vars.world.tile(x-5,y-5).build;
                if(bridge.link!=in.readInt()) throw new AssertionError("bridge "+bridge.link);
                for(int dx : new int[]{-5,-2}) {
                    var links=Vars.world.tile(x+dx,y-1).build.power.links;
                    if(links.size!=1 || in.readInt()!=links.first()) throw new AssertionError("node "+links);
                }
                var cpu = (LogicBuild)Vars.world.tile(x-3,y-3).build;
                var cell = (MemoryBuild)Vars.world.tile(x-1,y-3).build;
                for(int tick=1; tick<=480; tick++) {
                    arc.util.Time.delta=1;
                    cpu.updateConsumption();
                    cpu.updateTile();
                    var result = CheckLogicControl.obj(null);
                    cell.read(CheckLogicControl.num(5),result);
                    double expected=in.readDouble();
                    if(expected!=result.num())throw new AssertionError("link "+tick+" expected "+expected+" saw "+result.num());
                    if(tick==360) {
                        var frame=new DataInputStream(new ByteArrayInputStream(in.readNBytes(in.readInt())));
                        if(frame.readInt()!=cell.pos() || frame.readShort()!=cell.block.id) throw new AssertionError("cell address");
                        cell.readSync(Reads.get(frame),cell.version());
                        if(frame.read()!=-1) throw new AssertionError("trailing cell bytes");
                    }
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing samples");
        }
        System.out.println("OK placed schematic deployments=2 payloads=4 nodes=4 bridges=2 ticks=960 snapshots=2");
    }

    static void verify(Path dir) throws Exception {
        int tiles = 0, configs = 0;
        try (var in = new DataInputStream(Files.newInputStream(dir.resolve("legacy-schematics.bin")))) {
            for (int i=0; i<466; i++) {
                var design = Schematics.read(new ByteArrayInputStream(in.readNBytes(in.readInt())));
                int n = in.readInt();
                if (design.tiles.size != n) throw new AssertionError("block " + i + " size " + design.tiles.size + "/" + n);
                for (var tile : design.tiles) {
                    if (tile.x != in.readShort() || tile.y != in.readShort() ||
                        tile.block.id != in.readShort() || tile.rotation != in.readShort())
                        throw new AssertionError("changed placement " + i + " " + tile.block);
                    var raw = new ByteArrayOutputStream();
                    TypeIO.writeObject(Writes.get(new DataOutputStream(raw)), tile.config);
                    if (!Arrays.equals(raw.toByteArray(), in.readNBytes(in.readUnsignedShort())))
                        throw new AssertionError("wrong legacy config on " + tile.block + " at " + tile.x + " JAR=" + tile.config);
                    if (tile.config != null) configs++;
                    tiles++;
                }
            }
            if (in.read()!=-1) throw new AssertionError("trailing MSCH samples");
        }
        System.out.println("OK schematics v0 blocks=447 aliases=19 tiles=" + tiles + " typed=" + configs);
    }
}
