import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Unit;
import mindustry.io.TypeIO;
import mindustry.logic.*;
import mindustry.world.blocks.logic.MemoryBlock.MemoryBuild;

/** Drive the shipped memory reader, writer and executor with a deterministic program. */
public final class CheckMemory {
    static final String TEXT = "á\0😀+";

    static LVar num(double v) { return CheckLogicControl.num(v); }
    static LVar obj(Object v) { return CheckLogicControl.obj(v); }

    static LVar sample(int tick, MemoryBuild cell, Unit unit) {
        return switch (tick % 10) {
            case 0 -> obj(TEXT);
            case 1 -> obj(Team.crux);
            case 2 -> obj(cell);
            case 3 -> obj(unit);
            case 4 -> obj(Vars.content.unit(0));
            case 5 -> obj(Vars.content.liquid(0));
            case 6 -> obj(Vars.content.item(1));
            case 7 -> obj(Vars.content.block(259));
            case 8 -> obj(null);
            default -> num(-1.25 * tick);
        };
    }

    static void restore(MemoryBuild cell, byte[] bytes, byte version) throws IOException {
        var in = new DataInputStream(new ByteArrayInputStream(bytes));
        cell.read(Reads.get(in), version);
        if (in.read() != -1) throw new AssertionError("trailing memory in revision " + version);
        cell.afterReadAll();
    }

    static void compare(String context, byte[] rust, byte[] jar) {
        int index = Arrays.mismatch(rust, jar);
        if (index >= 0) throw new AssertionError(context + " offset " + index
                + " Oxide=" + (index < rust.length ? rust[index] : "EOF")
                + " JAR=" + (index < jar.length ? jar[index] : "EOF"));
    }

    static void read(DataInputStream data, String context, LExecutor exec, LVar target, int index) throws IOException {
        LVar result = obj(null);
        new LExecutor.ReadI(target, num(index), result).run(exec);
        var out = new ByteArrayOutputStream();
        TypeIO.writeObject(Writes.get(new DataOutputStream(out)), result.isobj ? result.objval : result.numval);
        compare(context + " read " + index, data.readNBytes(out.size()), out.toByteArray());
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        Unit unit = Vars.content.unit(0).create(Team.sharded);
        unit.id = 890;
        unit.add();
        var old = new ByteArrayOutputStream();
        var legacy = new DataOutputStream(old);
        legacy.writeInt(72);
        for (int i = 0; i < 72; ++i) legacy.writeDouble(i + 0.25);
        var exec = CheckLogicControl.executor(unit);
        try (var data = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0], "logic-memory.bin"))))) {
            for (int block : new int[]{435, 436, 444}) {
                var tile = Vars.world.tile(14, 14);
                tile.setBlock(Vars.content.block(block), Team.sharded, 0);
                var cell = (MemoryBuild)tile.build;
                restore(cell, old.toByteArray(), (byte)0);
                for (int tick = 0; tick < 480; ++tick) {
                    exec.privileged = tick % 7 >= 3;
                    cell.team = tick % 13 < 3 ? Team.crux : Team.sharded;
                    String context = cell.block.name + " tick=" + tick;
                    int address = switch (tick % 29) {
                        case 0 -> -1;
                        case 1 -> 64;
                        case 2 -> 511;
                        case 3 -> 512;
                        default -> tick % 57;
                    };
                    new LExecutor.WriteI(obj(cell), num(address), sample(tick, cell, unit)).run(exec);
                    read(data, context, exec, obj(cell), address);
                    read(data, context, exec, obj(cell), (tick + 12) % 69);
                    read(data, context, exec, obj(TEXT), tick % 8 - 1);
                    if ((tick + 1) % 60 == 0) {
                        var out = new ByteArrayOutputStream();
                        cell.write(Writes.get(new DataOutputStream(out)));
                        byte[] bytes = data.readNBytes(data.readInt());
                        compare(context + " memory", bytes, out.toByteArray());
                        if (tick == 359) restore(cell, bytes, cell.version());
                    }
                }
            }
            if (data.read() != -1) throw new AssertionError("extra instructions");
        }
        System.out.println("OK typed memory build=" + Version.buildString() + " ticks=1440 reads=4320 saves=24");
    }
}
