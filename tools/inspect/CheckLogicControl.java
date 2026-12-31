import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.net.Net;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Evaluate the public logic instructions on initialized units and buildings. */
public final class CheckLogicControl {
    static void init() {
        Vars.headless = true;
        Core.app = new arc.mock.MockApplication();
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new GameState();
        Vars.content.init();
        Vars.world = new World();
        Vars.net = new Net(null);
        Vars.player = Player.create();
        Groups.init();
        Vars.indexer = new BlockIndexer();
        Vars.world.resize(32,32).fill();
        Vars.world.beginMapLoad();
        Vars.state.rules.unitCap = 1000;
        Vars.state.rules.logicUnitControl = true;
        Time.delta = 1f;
    }

    static LVar obj(Object value) {
        LVar v = new LVar("value");
        v.setobj(value);
        return v;
    }

    static LVar num(double value) {
        LVar v = new LVar("value");
        v.setnum(value);
        return v;
    }

    static LExecutor executor(Unit unit) {
        var exec = new LExecutor();
        exec.team = Team.sharded;
        exec.unit = obj(unit);
        exec.thisv = obj(null);
        return exec;
    }

    static void equal(String label, int server, int jar) {
        if (server != jar) throw new AssertionError(label + " Oxide=" + server + " JAR=" + jar);
    }

    static void stack(DataInputStream data, Unit unit, String context) throws IOException {
        equal(context + " stack type", data.readShort(), unit.stack.item.id);
        Object first = unit.senseObject(LAccess.firstItem);
        equal(context + " first item", data.readShort(), first instanceof mindustry.type.Item i ? i.id : -1);
        for (var item : new mindustry.type.Item[]{Items.copper, Items.lead}) {
            double value = unit.sense(item);
            equal(context + " sensor " + item.name, data.readInt(), Double.isNaN(value) ? -1 : (int)value);
        }
    }

    static void itemTrace(Path dir) throws Exception {
        int cases = 0, campaign = 0, debits = 0;
        try (var data = new DataInputStream(Files.newInputStream(dir.resolve("logic-items.bin")))) {
            for (int n = 0; n < 72; ++n) {
                Vars.state.rules.sector = null;
                int block = data.readShort(), id = data.readShort(), count = data.readInt();
                Unit unit = Vars.content.unit(id).create(Team.sharded);
                unit.add();
                var tile = Vars.world.tile(14,14);
                if (tile.block().id != block) tile.setBlock(Vars.content.block(block), Team.sharded, 0);
                Building build = tile.build;
                if (build instanceof CoreBuild c) c.storageCapacity = c.block.itemCapacity;
                build.items.clear();
                build.items.set(Items.copper, 200);
                build.items.set(Items.lead, 298);
                var deltas = n < 36 ? null : new CheckCampaign.Deltas(CheckCampaign.sector("serpulo-170"));
                for (int step = 0; step < count; ++step) {
                    Time.time = data.readInt();
                    int op = data.readUnsignedByte(), amount = data.readInt();
                    unit.set(data.readFloat(), data.readFloat());
                    build.team = data.readBoolean() ? Team.crux : Team.sharded;
                    Vars.state.rules.onlyDepositCore = data.readBoolean();
                    var exec = executor(unit);
                    if (op < 2) {
                        new LExecutor.UnitControlI(LUnitControl.itemTake, obj(build), obj(Vars.content.item(op)),
                            num(amount), num(0), num(0)).run(exec);
                    } else {
                        new LExecutor.UnitControlI(LUnitControl.itemDrop, obj(op == 3 ? Blocks.air : build),
                            num(amount), num(0), num(0), num(0)).run(exec);
                    }
                    String context = unit.type.name + " " + build.block.name + " step=" + step;
                    stack(data, unit, context);
                    for (var item : new mindustry.type.Item[]{Items.copper, Items.lead}) {
                        equal(context + " carried " + item.name, data.readInt(), unit.item() == item ? unit.stack.amount : 0);
                        equal(context + " stored " + item.name, data.readInt(), build.items.get(item));
                        if (deltas != null) {
                            deltas.compare(data, item, context);
                            if (deltas.core(item) < 0) debits++;
                        }
                    }
                    if (deltas == null) cases++; else campaign++;
                }
                unit.remove();
            }
            if (data.read() != -1 || cases != 648 || campaign != cases || debits == 0) throw new AssertionError("incomplete item trace");
        }
        System.out.println("OK LExecutor transfers=" + cases + " units=12 blocks=3 campaign=" + campaign + " negative=" + debits);
    }

    public static void main(String[] args) throws Exception {
        init();
        itemTrace(Path.of(args[0]));
    }
}
