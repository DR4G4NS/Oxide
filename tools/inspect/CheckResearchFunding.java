import arc.files.Fi;
import arc.struct.ObjectMap;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.core.*;
import mindustry.type.Sector;
import mindustry.ui.dialogs.CheckResearchView;
import mindustry.world.Tile;

/** Compare the real research inventory, including bases without the requested
 * resource. Record the keys of this JVM so Rust can replay its iteration order. */
public final class CheckResearchFunding {
    public static void main(String[] args) throws Exception {
        var dir = Path.of(args[0]);
        CheckRoundState.init(dir);
        var dialog = CheckResearchView.make();
        var saves = CheckResearchView.saves();
        Vars.state = new GameState();
        Vars.state.set(GameState.State.paused);
        for (int y = 0; y < 40; y++) for (int x = 0; x < 40; x++) {
            Vars.world.tiles.set(x, y, new Tile(x,y,33,0,0));
        }
        var core = Vars.world.tile(12,12);
        var rules = Vars.state.rules;
        int cases = 0, balances = 0;
        try (var input = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("funding.bin"))));
             var output = new DataOutputStream(new BufferedOutputStream(Files.newOutputStream(dir.resolve("charged.bin"))))) {
            for (int left = input.readInt(); left > 0; left--) {
                var item = Vars.content.item(input.readUnsignedByte());
                var planet = item.id == 0 ? Planets.serpulo : Planets.erekir;
                int count = input.readUnsignedShort(), active = input.readUnsignedShort();
                int request = input.readInt();
                if (rules.planet != planet || core.build == null) {
                    core.setBlock(planet.defaultCore, rules.defaultTeam, 0);
                    core.build.onProximityUpdate();
                }
                rules.planet = planet;
                rules.sector = planet.sectors.get(active);
                rules.waves = true;
                for (var s : planet.sectors) s.save = null;
                for (int i = 0; i < count; i++) {
                    var s = planet.sectors.get(i);
                    if (s.id != i) throw new AssertionError("sector index");
                    int flags = input.readUnsignedByte(), amount = input.readInt();
                    s.save = saves.new SaveSlot(new Fi("unused.msav"));
                    s.info.hasCore = (flags & 1) != 0;
                    s.info.waves = (flags & 2) != 0;
                    s.info.attack = (flags & 4) != 0;
                    s.info.storageCapacity = 500;
                    s.info.items.clear();
                    if (i == active) rules.defaultTeam.items().set(item, amount);
                    else s.info.items.set(item, amount);
                    output.writeInt(s.hashCode());
                }
                dialog.lastNode = planet.techTree;
                dialog.rebuildItems();
                var field = dialog.items.getClass().getDeclaredField("cache");
                field.setAccessible(true);
                var cache = (ObjectMap<?,?>)field.get(dialog.items);
                output.writeShort(cache.size);
                for (var key : cache.keys()) output.writeShort(((Sector)key).id);
                int available = dialog.items.get(item);
                int used = Math.min(request, available);
                dialog.items.remove(item, used);
                if (dialog.items.get(item) != available - used) throw new AssertionError("research total");
                output.writeInt(used);
                for (int i = 0; i < count; i++) {
                    output.writeInt(planet.sectors.get(i).items().get(item));
                    balances++;
                }
                cases++;
            }
            if (input.read() != -1) throw new AssertionError("trailing data");
        }
        System.out.println("OK research funding build=" + Version.buildString() + " cases=" + cases + " balances=" + balances);
    }
}
