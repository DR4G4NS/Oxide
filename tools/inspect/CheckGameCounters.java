import arc.Events;
import arc.struct.ObjectIntMap;
import java.io.*;
import java.nio.file.*;
import java.util.function.IntFunction;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.game.EventType.*;
import mindustry.world.*;
import mindustry.world.blocks.ConstructBlock;

/** Compare the official Logic listeners. Map totals can reset on every visit,
 * while a planet's history survives trips to other worlds. */
public final class CheckGameCounters {
    static int errors, samples, keys;
    static String at;

    static void compare(String name, int rust, int jar) {
        samples++;
        if (rust != jar && ++errors <= 18)
            System.err.println(at + " " + name + " Rust=" + rust + " JAR=" + jar);
    }

    static <T> void counts(DataInput in, String label, ObjectIntMap<T> actual,
                            IntFunction<T> get) throws IOException {
        int n = in.readUnsignedShort();
        compare(label + ".size", n, actual.size);
        var seen = new java.util.HashSet<T>();
        for (int i = 0; i < n; i++) {
            var key = get.apply(in.readShort());
            if (key == null || !seen.add(key)) throw new AssertionError("invalid key " + key);
            compare(label + "." + key, in.readInt(), actual.get(key, -1));
            keys++;
        }
    }

    static void snapshot(DataInput in) throws IOException {
        var m = Vars.state.stats;
        compare("built", in.readInt(), m.buildingsBuilt);
        compare("dismantled", in.readInt(), m.buildingsDeconstructed);
        compare("destroyed", in.readInt(), m.buildingsDestroyed);
        compare("created", in.readInt(), m.unitsCreated);
        compare("kills", in.readInt(), m.enemyUnitsDestroyed);
        compare("waves", in.readInt(), m.wavesLasted);
        counts(in, "placed", m.placedBlockCount, Vars.content::block);
        counts(in, "destroyed", m.destroyedBlockCount, Vars.content::block);
        for (var planet : new mindustry.type.Planet[]{Planets.serpulo, Planets.erekir}) {
            var p = planet.stats();
            compare("captures", in.readInt(), p.sectorsCaptured);
            compare("losses", in.readInt(), p.sectorsLost);
            compare("wave events", in.readInt(), p.wavesLasted);
            counts(in, "built", p.buildingsBuilt, Vars.content::block);
            counts(in, "dismantled", p.buildingsDeconstructed, Vars.content::block);
            counts(in, "destroyed", p.buildingsDestroyed, Vars.content::block);
            counts(in, "enemy buildings", p.enemyBuildingsDestroyed, Vars.content::block);
            counts(in, "produced", p.unitsProduced, Vars.content::unit);
            counts(in, "lost", p.unitsDestroyed, Vars.content::unit);
            counts(in, "enemies", p.enemyUnitsDestroyed, Vars.content::unit);
        }
    }

    static void step(int action, Team team, int id, Team builder) {
        var tile = Vars.world.tile(15, 15);
        tile.remove();
        var actor = builder == null ? null : UnitTypes.alpha.create(builder);
        switch (action) {
            case 0 -> ConstructBlock.constructFinish(tile, Vars.content.block(id), actor, (byte)0, team, null);
            case 1 -> {
                var block = Vars.content.block(id);
                tile.setBlock(ConstructBlock.get(block.size), team);
                ConstructBlock.deconstructFinish(tile, block, actor);
            }
            case 2 -> {
                tile.setBlock(Vars.content.block(id), team);
                tile.build.killed();
            }
            case 3 -> Events.fire(new UnitCreateEvent(Vars.content.unit(id).create(team), null));
            case 4 -> Events.fire(new UnitDestroyEvent(Vars.content.unit(id).create(team)));
            case 5 -> Events.fire(new WaveEvent());
            case 6 -> Events.fire(new SectorCaptureEvent(Vars.state.getSector(), true));
            case 7 -> Events.fire(new GameOverEvent(Team.crux));
            case 8 -> Vars.content.unit(id).create(team);
            default -> throw new AssertionError("unknown event " + action);
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckPathfinder.init(40, 40);
        Vars.logic = new Logic();
        Vars.fogControl = new FogControl();
        arc.Core.audio = new arc.mock.MockAudio();
        arc.Core.camera = new arc.graphics.Camera();
        Vars.state.rules.ghostBlocks = false;
        Vars.state.rules.damageExplosions = false;
        int steps = 0;
        try (var in = new DataInputStream(new BufferedInputStream(
                Files.newInputStream(Path.of(args[0], "game-counters.bin"))))) {
            for (int sector : new int[]{-1, 170, 10, 64}) {
                Vars.state.rules.sector = sector < 0 ? null :
                    (sector == 10 ? Planets.erekir : Planets.serpulo).sectors.get(sector);
                Vars.state.stats = new GameStats();
                var n = in.readUnsignedShort();
                for (int i = 0; i < n; i++) {
                    Vars.state.rules.defaultTeam = Team.get(in.readUnsignedByte());
                    int action = in.readUnsignedByte();
                    var team = Team.get(in.readUnsignedByte());
                    int id = in.readShort(), builder = in.readShort();
                    at = "sector=" + sector + " event=" + i + " action=" + action + " team=" + team;
                    step(action, team, id, builder < 0 ? null : Team.get(builder));
                    snapshot(in);
                    steps++;
                }
            }
            if (in.read() != -1) throw new AssertionError("extra events");
        }
        if (errors != 0) throw new AssertionError(errors + " statistic differences");
        System.out.println("OK game counters build=" + Version.buildString() + " visits=4 steps=" + steps
            + " comparisons=" + samples + " entries=" + keys);
    }
}
