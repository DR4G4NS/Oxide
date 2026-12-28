import arc.Core;
import arc.math.geom.Vec3;
import arc.util.noise.Noise;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.maps.planet.SerpuloPlanetGenerator;
import mindustry.world.Block;
import java.lang.reflect.Field;

/** Numerical inputs for the procedural Serpulo generator. No map tiles are stored. */
public final class InspectGeography {
    static Object field(Class<?> type, Object instance, String key) throws Exception {
        Field f = type.getDeclaredField(key);
        f.setAccessible(true);
        return f.get(instance);
    }

    public static void main(String[] args) throws Exception {
        Core.files = new arc.mock.MockFiles();
        mindustry.graphics.CacheLayer.init();
        CheckPathfinder.init(8, 8);
        var planet = Planets.serpulo;
        switch(args[0]) {
            case "sectors" -> {
                planet.updateBaseCoverage();
                System.out.println("# id size sides rotation threat center_xyz right_xyz top_xyz");
                for (var sector : planet.sectors) {
                    if (sector.preset != null) continue;
                    var r = sector.rect;
                    System.out.printf("%d\t%d\t%d\t%s\t%s",sector.id,sector.getSize(),sector.tile.corners.length,r.rotation,sector.threat);
                    for (Vec3 v : new Vec3[]{r.center, r.right, r.top}) System.out.printf("\t%s\t%s\t%s",v.x,v.y,v.z);
                    System.out.println();
                }
            }
            case "biomes" -> {
                System.out.println("# temperature rows by elevation columns, floor identifiers");
                var table = (Block[][])field(SerpuloPlanetGenerator.class,planet.generator,"arr");
                for (Block[] row : table) {
                    String sep = "";
                    for (Block b : row) {
                        System.out.print(sep + b.id);
                        sep = "\t";
                    }
                    System.out.println();
                }
            }
            case "borders" -> {
                var indices = (int[])field(Noise.class,null,"p");
                var vectors = (double[][])field(Noise.class,null,"g2");
                System.out.println("# permutation gradient_x gradient_y");
                for (int i = 0; i < 256; i++)
                    System.out.printf("%d\t%s\t%s%n", indices[i],vectors[i][0],vectors[i][1]);
            }
            case "floors" -> {
                System.out.println("# id wall decoration liquid water surface deep");
                for (Block b : Vars.content.blocks()) {
                    if (!b.isFloor()) continue;
                    var f = b.asFloor();
                    System.out.printf("%d\t%d\t%d\t%b\t%b\t%b\t%b%n",b.id, f.wall.id,f.decoration.id,f.isLiquid,
                        f.liquidDrop == mindustry.content.Liquids.water, f.hasSurface(),f.isDeep());
                }
            }
            default -> throw new IllegalArgumentException(args[0]);
        }
    }
}
