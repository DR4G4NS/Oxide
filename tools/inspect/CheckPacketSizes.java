import arc.Core;
import java.io.*;
import java.nio.*;
import java.nio.file.*;
import java.nio.charset.StandardCharsets;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.*;
import mindustry.gen.SetRulesCallPacket;
import mindustry.io.JsonIO;
import mindustry.net.ArcNetProvider;

/** Compare compressible rules near the wire and serializer limits.
 * Keep both writers independent. Their JSON representations have different
 * overhead, so vary the mission length to reach the same TypeIO size. */
final class CheckPacketSizes {
    static void check(Path folder) throws IOException {
        var codec = new ArcNetProvider.PacketSerializer();
        var packet = new SetRulesCallPacket();
        packet.rules = new Rules();
        packet.rules.mission = "a";
        int overhead = 4 + JsonIO.write(packet.rules).getBytes(StandardCharsets.UTF_8).length - 1;
        int accepted = 0, differences = 0;
        try (var in = new DataInputStream(Files.newInputStream(folder.resolve("packet-sizes.bin")))) {
            for (int size : new int[]{24995,24996,24997,25000,27500,30000,32766,32767,32768,32769}) {
                if (in.readInt() != size) throw new AssertionError("unexpected size");
                int count = in.readInt(), length = in.readUnsignedShort();
                packet.rules.mission = "a".repeat(size - overhead);
                if (4 + JsonIO.write(packet.rules).getBytes(StandardCharsets.UTF_8).length != size)
                    throw new AssertionError("bad native fixture");
                var nativeFrame = ByteBuffer.allocate(41000);
                boolean wrote;
                try {
                    codec.write(nativeFrame, packet);
                    wrote = nativeFrame.position() <= ArcNetProvider.clientReadBufferSize;
                } catch (BufferOverflowException | IndexOutOfBoundsException rejected) {
                    wrote = false;
                }
                if (wrote) {
                    accepted++;
                    if (Short.toUnsignedInt(nativeFrame.getShort(1)) != size)
                        throw new AssertionError("native size " + size);
                }
                if (wrote != (length != 0)) {
                    differences++;
                    System.err.println("size=" + size + " native=" + wrote + " rustFrame=" + length);
                }
                if (length == 0) continue;
                var incoming = ByteBuffer.wrap(in.readNBytes(length));
                if (incoming.limit()!=length || length>ArcNetProvider.clientReadBufferSize
                    || Short.toUnsignedInt(incoming.getShort(1))!=size || incoming.get(3)!=1)
                    throw new AssertionError("wire size " + size);
                var decoded = (SetRulesCallPacket)codec.read(incoming);
                decoded.handled();
                if (incoming.hasRemaining() || !decoded.rules.mission.equals("a".repeat(count)))
                    throw new AssertionError("decoded size " + size);
            }
            if (in.read()!=-1) throw new AssertionError("trailing packet data");
        }
        if (differences != 0 || accepted != 8)
            throw new AssertionError("differences=" + differences + " accepted=" + accepted);
        System.out.println("ArcNet rule sizes cases=10 accepted=" + accepted + " limit=" + ArcNetProvider.clientReadBufferSize);
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Vars.waves = new Waves();
        Core.files = new arc.mock.MockFiles();
        check(Path.of(args[0]));
    }
}
