import arc.Core;
import arc.Events;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.entities.Puddles;
import mindustry.game.EventType;
import mindustry.gen.Groups;
import mindustry.world.Tile;

/** Verify amount, accepting and every byte of Puddle.writeSync while the pools evolve. */
public final class CheckPuddles {
    static int bodies;
    static void check(DataInputStream data, Tile tile, int tick) throws IOException {
        var puddle = Puddles.get(tile);
        String label = "puddle "+tile.pos()+" tick="+tick;
        if (data.readBoolean() != (puddle != null)) throw new AssertionError(label+" presence");
        if (puddle == null) return;
        var reference = new ByteArrayOutputStream();
        puddle.writeSync(new Writes(new DataOutputStream(reference)));
        byte[] expected = reference.toByteArray();
        byte[] rust = data.readNBytes(expected.length);
        if (!Arrays.equals(expected,rust)) {
            try (var in = new DataInputStream(new ByteArrayInputStream(rust))) {
                throw new AssertionError(label+" byte="+Arrays.mismatch(expected,rust)
                    +" amount Oxide="+in.readFloat()+" JAR="+puddle.amount);
            }
        }
        try (var in = new DataInputStream(new ByteArrayInputStream(rust))) {
            puddle.readSync(new Reads(in));
            if (in.read()!=-1) throw new AssertionError(label+" trailing sync bytes");
        }
        CheckTerrain.equal(label+" incoming",data.readFloat(),puddle.accepting);
        ++bodies;
    }
    public static void main(String[] args) throws IOException {
        CheckTerrain.init();
        Core.app = new arc.mock.MockApplication();
        for (int y=0;y<32;++y) for(int x=0;x<32;++x)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Events.fire(new EventType.WorldLoadEvent());
        Groups.resize(-48f,-48f,352f,352f);
        try (var data = new DataInputStream(Files.newInputStream(Path.of(args[0],"puddle.bin")))) {
            for (var liquid : Vars.content.liquids()) {
                Tile tile = Vars.world.tile(6+liquid.id,6);
                Puddles.deposit(tile,Vars.world.tile(5+liquid.id,6),liquid,10f);
                for (int tick=0;tick<=480;++tick) {
                    if (tick>0) Groups.all.update();
                    check(data,tile,tick);
                }
            }
            Tile center = Vars.world.tile(14,14);
            var water = Vars.content.liquid(0);
            Puddles.deposit(center,water,70f);
            for (int tick=1;tick<=480;++tick) {
                if (tick==80 || tick==162 || tick==358 || tick==361) {
                    Puddles.deposit(center,water,8f);
                    Puddles.deposit(center,water,13f);
                }
                Groups.all.update();
                check(data,center,tick);
                check(data,Vars.world.tile(15,14),tick);
                check(data,Vars.world.tile(14,15),tick);
                check(data,Vars.world.tile(13,14),tick);
                check(data,Vars.world.tile(14,13),tick);
            }
            if (data.read()!=-1) throw new AssertionError("Trailing pool data");
        }
        System.out.println("OK Puddle.writeSync liquids=11 ticks=480 bodies="+bodies);
    }
}
