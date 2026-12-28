import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.ctype.UnlockableContent;
import mindustry.game.*;
import mindustry.gen.Player;
import mindustry.net.NetworkIO;
import mindustry.type.*;
import mindustry.world.Tile;

/** Exercise the production and liquid callbacks on a server. The host can
 * announce a resource that NetworkIO omits from the reconnecting tech tree. */
public final class CheckResourceEvents {
    static int cases, samples, worlds;

    static void compare(DataInputStream in, int scenario, UnlockableContent content) throws Exception {
        Vars.state = new GameState();
        Vars.state.map = new mindustry.maps.Map(null, 40, 40,
            arc.struct.StringMap.of("name", "Resources"), false, 1);
        Vars.indexer = new mindustry.ai.BlockIndexer();
        var rules = Vars.state.rules;
        rules.defaultTeam = scenario == 2 ? Team.malis : Team.sharded;
        var team = scenario == 1 ? Team.crux : rules.defaultTeam;
        var sector = scenario == 2 ? Planets.erekir.sectors.get(10) : Planets.serpulo.sectors.get(170);
        var delta = new CheckCampaign.Deltas(sector);
        if (scenario == 3) rules.sector = null;
        CheckStatusDiscovery.context = "scenario=" + scenario + " " + content.name;
        CheckStatusDiscovery.check(in.readUTF().equals(content.name), "resource name");
        content.clearUnlock();
        rules.researched.add(content);
        var research = new MapObjectives.ResearchObjective(content);
        var produce = new MapObjectives.ProduceObjective(content);
        var tile = Vars.world.tile(16, 16);
        tile.setBlock(content instanceof Item ? Blocks.graphitePress : Blocks.liquidRouter, team, 0);
        for (int step = 0; step < 3; step++) {
            CheckStatusDiscovery.sent.clear();
            if (content instanceof Item item) {
                if (step > 0) tile.build.produced(item, step * 7);
            } else if (content instanceof Liquid liquid) {
                tile.build.liquids.clear();
                tile.build.liquids.add(liquid, switch(step) {
                    case 0 -> 0.0001f;
                    case 1 -> Math.nextUp(0.0001f);
                    default -> 1f;
                });
                tile.build.updateTile();
            }
            CheckStatusDiscovery.check(in.readBoolean() == research.update(), "research step " + step);
            CheckStatusDiscovery.check(in.readBoolean() == produce.update(), "produce step " + step);
            if (content instanceof Item item) {
                CheckStatusDiscovery.check(in.readInt() == delta.produced(item), "production total step " + step);
            }
            if (step == 2 && rules.sector != null) {
                var player = Player.create();
                player.team(rules.defaultTeam);
                NetworkIO.writeWorld(player, OutputStream.nullOutputStream());
                CheckStatusDiscovery.check(in.readBoolean() == rules.researched.contains(content), "join research");
                worlds++;
            }
            CheckStatusDiscovery.comparePackets(in, content);
            samples++;
        }
        cases++;
    }

    public static void main(String[] args) throws Exception {
        var dir = Path.of(args[0]);
        CheckRoundState.init(dir);
        CheckStatusDiscovery.capture();
        for (int y = 0; y < 40; y++) for (int x = 0; x < 40; x++)
            Vars.world.tiles.set(x, y, new Tile(x, y, 33, 0, 0));
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("resources.bin"))))) {
            for (int scenario = 0; scenario < 4; scenario++) {
                for (var item : Vars.content.items()) compare(in, scenario, item);
                for (var liquid : Vars.content.liquids()) compare(in, scenario, liquid);
            }
            CheckStatusDiscovery.check(in.read() == -1, "trailing data");
        }
        System.out.println("OK resource events build=" + Version.buildString() + " cases=" + cases +
            " samples=" + samples + " packets=" + CheckStatusDiscovery.packets + " worlds=" + worlds);
    }
}
