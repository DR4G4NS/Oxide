import arc.math.Mathf;
import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Items;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.world.Tile;
import mindustry.world.blocks.defense.MendProjector.MendBuild;

/** Run a native, uninterrupted scene while Rust imports the old map-only
 * records and resumes the resulting JSON twice. No adjacency to a core. */
public final class CheckMapRecords {
    static Building place(int x, int y, int block) {
        var tile = Vars.world.tile(x,y);
        tile.setBlock(Vars.content.block(block), Team.sharded, 0);
        Vars.indexer.addIndex(tile);
        tile.build.updateProximity();
        return tile.build;
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Vars.world.resize(40,40).fill();
        for (int y=0;y<40;y++) for(int x=0;x<40;x++) {
            Vars.world.tiles.set(x,y,new Tile(x,y,33,x==6 && y==5 ? 167 : 0,0));
        }
        var core=place(20,20,339);
        core.items.add(Items.coal,10);
        var drill=place(6,5,325);
        var press=place(23,6,181);
        press.items.add(Items.coal,4);
        var wall=place(10,29,216);
        wall.health=120;
        Mathf.rand.setSeed(1111);
        var mender=(MendBuild)place(7,29,245);
        Vars.state.teams.updateTeamStats();
        if (drill.senseObject(mindustry.logic.LAccess.firstItem) != Items.copper)
            throw new AssertionError("missing copper under the drill");
        var blocks=List.of(drill,press,mender,wall);
        int syncs=0;
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        Time.delta=1;
        try (var in=new DataInputStream(new BufferedInputStream(
                Files.newInputStream(Path.of(args[0],"compact-map.bin"))))) {
            float charge=in.readFloat();
            if (Float.compare(charge,mender.charge)!=0)
                throw new AssertionError("initial charge Rust="+charge+" JAR="+mender.charge);
            for (int tick=1;tick<=1500;tick++) {
                Time.update();
                Vars.state.updateId++;
                mender.power.status=(tick<=420 || tick>=880 && tick<=899) ? 0 :
                    (tick>=900 && tick<=1100 ? 0.4f : 1);
                for (var b:blocks) b.update();
                if (core.items.get(Items.coal)!=10 || core.items.total()!=10 || tick<=420 && wall.health!=120f)
                    throw new AssertionError("unconnected block transfer at tick "+tick);
                for (var b:blocks) {
                    var bytes=new ByteArrayOutputStream();
                    b.writeSync(Writes.get(new DataOutputStream(bytes)));
                    byte[] rust=in.readNBytes(in.readUnsignedShort());
                    byte[] jar=bytes.toByteArray();
                    if (!Arrays.equals(rust,jar)) {
                        var h=HexFormat.of();
                        throw new AssertionError("tick="+tick+" block="+b.block+" offset="+Arrays.mismatch(rust,jar)
                            +" Rust="+h.formatHex(rust)+" JAR="+h.formatHex(jar));
                    }
                    syncs++;
                }
            }
            if (in.read()!=-1) throw new AssertionError("extra compact map bytes");
        }
        if (!(wall.health>120)) throw new AssertionError("unrepaired wall");
        System.out.printf("OK compact map build=%s ticks=1500 syncs=%d copper=%d graphite=%d coal=%d%n",
            Version.buildString(),syncs,drill.items.get(Items.copper),press.items.get(Items.graphite),core.items.get(Items.coal));
    }
}
