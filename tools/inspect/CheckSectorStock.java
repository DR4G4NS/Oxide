import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Groups;
import mindustry.io.JsonIO;
import mindustry.type.ItemSeq;
import mindustry.type.Sector;

/** Follow a real shared ItemModule through SectorInfo, save/load,
 * ItemSeq credits and debits, a universe turn and the next visit. */
public final class CheckSectorStock {
    private static int cases, readings, restarts;
    private static String label;

    private static void compare(DataInputStream in, Sector sector, String phase) throws IOException {
        var items = sector.items();
        for (var item : Vars.content.items()) {
            int rust = in.readInt(), official = items.get(item);
            if (rust != official)
                throw new AssertionError(label + " " + phase + " " + item.name + " Rust=" + rust + " JAR=" + official);
            readings++;
        }
    }

    private static void visit(DataInputStream in) throws Exception {
        var block = Vars.content.block(in.readShort());
        int mode = in.readUnsignedByte();
        boolean attacked = (mode & 1) != 0;
        label = block.name + " mode=" + mode;
        Vars.world.setGenerating(true);
        Groups.clear();
        CheckShipping.init();
        Vars.world.setGenerating(false);
        var home = CheckShipping.live;
        var rules = Vars.state.rules;
        rules.coreIncinerates = true;
        rules.waves = attacked;
        rules.attackMode = false;
        var core = CheckCoreStorage.put(12, 12, block, Team.sharded);
        var store = CheckCoreStorage.put(13 + block.size / 2, 12, Vars.content.block(345), Team.sharded);
        int cap = Team.sharded.core().storageCapacity;
        if (store.items != core.items || cap != in.readInt()) throw new AssertionError(label + " capacity " + cap);
        for (var item : Vars.content.items()) core.items.set(item, item.id == 0 ? cap - 1 : cap);
        int[] amounts = {102, 64, 15, 8, 25};
        for (int i = 0; i < amounts.length; i++) {
            var item = Vars.content.item(i);
            if (store.acceptStack(item, amounts[i], null) != amounts[i])
                throw new AssertionError(label + " rejected stack " + i);
            store.handleStack(item, amounts[i], null);
        }
        if ((mode & 2) != 0) {
            Time.time = 60;
            Time.setInternalTime(60);
            home.info.update();
        }
        home.info.prepare(home);
        rules.sector = CheckShipping.west;
        compare(in, home, "depart");
        if ((mode & 4) != 0) {
            home.loadInfo();
            restarts++;
        }
        compare(in, home, "readback");
        var receipt = new ItemSeq();
        receipt.add(Vars.content.item(1), 10);
        home.addItems(receipt);
        compare(in, home, "arrival");
        if (!attacked) {
            home.removeItem(Vars.content.item(0), 5);
            var cost = new ItemSeq();
            cost.add(Vars.content.item(2), 2);
            home.removeItems(cost);
            var cargo = new ItemSeq();
            cargo.add(Vars.content.item(2), 8);
            cargo.add(Vars.content.item(3), 14);
            home.removeItems(cargo);
        }
        compare(in, home, "charged");
        Vars.universe.runTurn();
        compare(in, home, "turn");
        rules.sector = home;
        home.info.write();
        compare(in, home, "resume");
        cases++;
    }

    public static void main(String[] args) throws Exception {
        var path = Path.of(args[0]);
        CheckRoundState.init(path);
        Core.settings.setJson(JsonIO.json);
        CheckShipping.legacy = true;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(path.resolve("sector-stock.bin"))))) {
            while (in.available() != 0) visit(in);
        }
        System.out.println("OK sector stock build=" + Version.buildString() + " cases=" + cases
            + " restarts=" + restarts + " readings=" + readings);
    }
}
