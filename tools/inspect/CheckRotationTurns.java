import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.input.InputHandler;
import mindustry.world.*;

/** Compare active group order across sleep, rotation and another sleep. */
public final class CheckRotationTurns {
    static void check(Path dir) throws IOException {
        Map<String,Integer> errors = new LinkedHashMap<>();
        int layouts = 0, asleep = 0, plans = 0, samples = 0;
        Vars.fogControl = new FogControl();
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("rotation-turns.bin"))))) {
            while (in.available() != 0) {
                Groups.clear();
                Time.clear();
                Time.delta = 1;
                Vars.state = new GameState();
                Vars.state.rules.enemyCoreBuildRadius = 0;
                Vars.state.rules.infiniteResources = true;
                Vars.indexer = new BlockIndexer();
                Vars.world.setGenerating(true);
                Vars.world.resize(32,32).fill();
                var block = Vars.content.block(in.readShort());
                if (block.id == 296) {
                    var planet = mindustry.content.Planets.erekir;
                    Vars.state.rules.planet = planet;
                    Vars.state.rules.env = planet.defaultEnv;
                }
                boolean plan = in.readBoolean();
                int owner = in.readUnsignedByte(), turn = in.readUnsignedByte();
                Building[] pair = new Building[2];
                for (int i = 0; i < 2; i++) {
                    var tile = new Tile(12+i, 12, 33, 0, 0);
                    Vars.world.tiles.set(tile.x,tile.y,tile);
                    tile.setBlock(block, i == 0 ? Team.sharded : Team.get(owner), 0);
                    pair[i] = tile.build;
                }
                Vars.world.setGenerating(false);
                for (var b : pair) b.updateProximity();
                for (int tick = 0; tick < 148; tick++) {
                    Time.update();
                    if (tick == turn) {
                        if (plan) {
                            Build.beginPlace(null,block,Team.sharded,12,12,1,null);
                            plans++;
                        } else {
                            InputHandler.rotateBlock(null, pair[0], true);
                        }
                        if (pair[0].rotation != 1 || pair[0] != Vars.world.build(12,12))
                            throw new AssertionError("rotation "+block+" plan="+plan);
                    }
                    Groups.build.update();
                    for (int i = 0; i < pair.length; i++) {
                        var b = pair[i];
                        int slot = Groups.build.rawSeq().indexOf(b,true);
                        int expected = in.readUnsignedByte(), rust = in.readInt();
                        if (expected != b.rotation || rust != slot) {
                            String key = (plan ? "plan" : "rotate") + i;
                            if (errors.merge(key,1,Integer::sum) < 3)
                                System.err.println(key+" trial="+layouts+" tick="+tick+" rust="+rust+" JAR="+slot);
                        }
                        if (slot < 0) asleep++;
                        samples++;
                    }
                }
                layouts++;
            }
        }
        String summary = "Rotation turns cases="+layouts+" plans="+plans+" samples="+samples+" sleeping="+asleep;
        if (layouts != 56 || plans != 28 || samples != 16576 || asleep != 5810 || !errors.isEmpty())
            throw new AssertionError(summary+" mismatches="+errors);
        System.out.println(summary);
    }

    public static void main(String[] args) throws IOException {
        Version.init();
        CheckLogicControl.init();
        check(Path.of(args[0]));
    }
}
