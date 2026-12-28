import arc.Core;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.core.Version;
import mindustry.maps.planet.SerpuloPlanetGenerator;
import mindustry.world.TileGen;
import mindustry.world.WorldParams;

/** Compare the underlying planet and the first independent terrain passes. */
public final class CheckGeography extends SerpuloPlanetGenerator {
    static DataInputStream data;
    static int count, samples, tilesCompared;
    static Map<String,Integer> errors = new TreeMap<>();
    static void compare(String key, int id, int x, int y, int actual) {
        try {
            int expected = data.readInt();
            if (expected != actual && errors.merge(key,1,Integer::sum) < 4)
                System.err.printf("%s sector %d (%d,%d) JAR %d vs Rust %d%n", key,id,x,y,actual,expected);
        } catch(IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    void layer(String name) {
        for (var tile : tiles) {
            compare(name,sector.id,tile.x,tile.y,(tile.floorID() << 16) | tile.blockID());
            tilesCompared++;
        }
    }

    @Override protected void generate() {
        layer("initial");
        cells(4);
        layer("cells");
        distort(10,12);
        layer("distort");
        for (var tile : tiles)
            compare("rim",sector.id,tile.x,tile.y,(int)Vars.world.getDarkness(tile.x,tile.y));
    }

    void run() throws IOException {
        var planet = Planets.serpulo;
        planet.updateBaseCoverage();
        for (var part : planet.sectors) {
            if (part.preset != null) continue;
            if (part.hasEnemyBase()) throw new AssertionError("unexpected procedural base "+part.id);
            sector = Vars.state.rules.sector = part;
            int size = part.getSize();
            compare("id",part.id,0,0,part.id);
            compare("size",part.id,0,0,size);
            compare("threat",part.id,0,0,Float.floatToRawIntBits(part.threat));
            Vars.world.resize(size,size);
            var tile = new TileGen();
            for (int row=0;row<13;row++) for (int col=0;col<13;col++) {
                int x=(size-1)*col/12, y=(size-1)*row/12;
                var point=part.rect.project((float)x/size,(float)y/size);
                compare("px",part.id,x,y,Float.floatToRawIntBits(point.x));
                compare("py",part.id,x,y,Float.floatToRawIntBits(point.y));
                compare("pz",part.id,x,y,Float.floatToRawIntBits(point.z));
                compare("edge",part.id,x,y,(int)Vars.world.getDarkness(x,y));
                tile.reset();
                genTile(point,tile);
                compare("biome",part.id,x,y,(tile.floor.id << 16) | tile.block.id);
                compare("field",part.id,x,y,Float.floatToRawIntBits(noise(x,y,3,0.56,11,1)));
                samples++;
            }
            count++;
        }
        for (int id : new int[]{1,12,32,93,152,153}) {
            var part=planet.sectors.get(id);
            Vars.state.rules.sector=part;
            int size=part.getSize();
            generate(Vars.world.resize(size,size),part,new WorldParams());
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        Core.files = new arc.mock.MockFiles();
        mindustry.graphics.CacheLayer.init();
        CheckPathfinder.init(8,8);
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"geography.bin"))))) {
            data = in;
            new CheckGeography().run();
            if (in.read()!=-1) throw new AssertionError("trailing geography");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.printf("OK geography build=%s sectors=%d samples=%d tiles=%d%n",Version.buildString(),count,samples,tilesCompared);
    }
}
