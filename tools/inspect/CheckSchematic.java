import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.game.Schematics;
import mindustry.io.TypeIO;

/** Decode the old integer version of every vanilla configuration with the pinned JAR. */
final class CheckSchematic {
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
