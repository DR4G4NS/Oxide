import arc.Core;
import arc.Events;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.ai.types.*;
import mindustry.content.Blocks;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.input.InputHandler;
import mindustry.net.Net;
import mindustry.world.Tile;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Run the actual controller and BlockIndexer against the Rust decisions. */
public final class CheckOrders {
    private static int commands, legal, filters, targets, queries;
    private static CoreBuild core;

    private static void setup(DataInputStream data) throws Exception {
        Vars.headless = true;
        Core.app = new arc.mock.MockApplication();
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new GameState();
        Vars.content.init();
        Vars.world = new World();
        Vars.net = new Net(null);
        Groups.init();
        Vars.player = Player.create();
        Vars.player.team(Team.sharded);
        Vars.player.name = "test";
        Vars.indexer = new BlockIndexer();
        Vars.world.resize(40, 40).fill();
        Vars.world.beginMapLoad();
        int sites = data.readInt();
        for (int i = 0; i < sites; i++) {
            int pos = data.readInt(), x = pos >> 16, y = pos & 65535;
            Vars.world.tiles.set(x, y, new Tile(x, y, 33, data.readShort(), data.readShort()));
        }
        Vars.world.tile(20,20).setBlock(Blocks.coreShard, Team.sharded, 0);
        core = (CoreBuild)Vars.world.build(20,20);
        Vars.state.teams.registerCore(core);
        Events.fire(new EventType.WorldLoadEvent());
        Time.time = 1000f;
        Time.delta = 1f;
    }

    private static void check(String label, int rust, int client) {
        if (rust != client) throw new AssertionError(label + " Oxide=" + rust + " JAR=" + client);
    }

    private static void compareCommands(DataInputStream data) throws Exception {
        for (var type : Vars.content.units()) {
            Unit unit = type.create(Team.sharded);
            unit.set(80f,80f);
            Groups.unit.add(unit);
            int[] ids = {unit.id};
            for (var command : Vars.content.unitCommands()) {
                boolean allowed = unit.controller() instanceof CommandAI && type.allowCommand(unit, command);
                check(type.name + " " + command, data.readBoolean() ? 1 : 0, allowed ? 1 : 0);
                commands++;
                if (!allowed) continue;
                legal++;
                InputHandler.setUnitCommand(Vars.player, ids, command);
                int mask = 0;
                for (var stance : Vars.content.unitStances()) {
                    if (type.allowStance(unit, stance)) mask |= 1 << stance.id;
                }
                check(type.name + " " + command + " stances", data.readInt(), mask);
            }
            if (unit.controller() instanceof CommandAI ai && type.allowCommand(unit, UnitCommand.mineCommand)) {
                InputHandler.setUnitCommand(Vars.player, ids, UnitCommand.mineCommand);
                for (int signed : new int[]{-7, 8, 9, -8, 14, 13, 11, 15, 24, 16, 7}) {
                    InputHandler.setUnitStance(Vars.player, ids, Vars.content.unitStance(Math.abs(signed)), signed >= 0);
                    int mask = 0;
                    for (var stance : Vars.content.unitStances()) if (ai.hasStance(stance)) mask |= 1 << stance.id;
                    check(type.name + " filter " + signed, data.readInt(), mask);
                    filters++;
                    for (int stock = 0; stock < 3; stock++) {
                        for (var item : Vars.content.items()) {
                            core.items.set(item, stock == 0 ? 0 : stock == 1 ? 22 - item.id : (item.id + 1) % 7);
                        }
                        var miner = new MinerAI();
                        miner.unit(unit);
                        miner.updateMovement();
                        check(type.name + " item " + signed + "/" + stock, data.readShort(),
                            miner.targetItem == null ? -1 : miner.targetItem.id);
                        targets++;
                    }
                }
            }
            Groups.unit.remove(unit);
        }
    }

    private static void compareOres(DataInputStream data) throws Exception {
        for (int pass = 0; pass < 3; ++pass) {
            if (pass > 0) {
                Tile t = Vars.world.tile(0, 0);
                t.setBlock(pass == 1 ? Blocks.stoneWall : Blocks.air);
                Events.fire(new EventType.TileChangeEvent().set(t));
            }
            for (var point : new float[][]{{0,0},{160,160},{220,96},{310,310},{91.5f,225.5f}}) {
                for (var item : Vars.content.items()) {
                    for (boolean wall : new boolean[]{false,true}) {
                        Tile result = wall ? Vars.indexer.findClosestWallOre(point[0],point[1],item)
                                           : Vars.indexer.findClosestOre(point[0],point[1],item);
                        check("ore " + pass + "/" + item.name + " wall=" + wall, data.readInt(),
                            result == null ? -1 : result.pos());
                        queries++;
                    }
                }
            }
        }
    }

    private static void compareTicks(Path dir) throws Exception {
        try (var data = new DataInputStream(Files.newInputStream(dir.resolve("miner-ticks.bin")))) {
            core.items.clear();
            core.storageCapacity = core.block.itemCapacity;
            core.items.set(Vars.content.item(0), 100);
            Vars.state.rules.unitCap = 15;
            var lead = Vars.content.item(1);
            Unit unit = Vars.content.unit(20).create(Team.sharded);
            Tile ore = Vars.world.tile(2, 1);
            for (int tick = 1; tick <= 800; ++tick) {
                // Fix the position so this trace isolates mining from flight.
                unit.set(ore);
                unit.vel.setZero();
                unit.update();
                check("mineTile tick " + tick, data.readInt(), unit.mineTile == null ? -1 : unit.mineTile.pos());
                float rust = data.readFloat();
                if (rust != unit.mineTimer) throw new AssertionError("mineTimer tick " + tick
                    + " Oxide=" + rust + " JAR=" + unit.mineTimer);
                check("lead carried tick " + tick, data.readInt(), unit.stack.item == lead ? unit.stack.amount : 0);
                check("lead stored tick " + tick, data.readInt(), core.items.get(lead));
                Time.update();
            }
            var poly = Vars.content.unit(21).create(Team.sharded);
            Groups.unit.add(poly);
            var ai = poly.command();
            ai.command(UnitCommand.moveCommand);
            ai.targetPos = new arc.math.geom.Vec2(50,70);
            ai.commandQueue.add(new arc.math.geom.Vec2(120,144));
            for (boolean stop : new boolean[]{false, true}) {
                if (stop) InputHandler.setUnitStance(Vars.player, new int[]{poly.id}, UnitStance.stop, true);
                else InputHandler.setUnitCommand(Vars.player, new int[]{poly.id}, UnitCommand.repairCommand);
                check("active target", data.readBoolean() ? 1 : 0, ai.targetPos == null ? 0 : 1);
                check("queued targets", data.readInt(), ai.commandQueue.size);
            }
            if (data.read() != -1) throw new AssertionError("trailing tick trace");
        }
    }

    public static void main(String[] args) throws Exception {
        try (var data = new DataInputStream(Files.newInputStream(Path.of(args[0], "orders.bin")))) {
            setup(data);
            compareCommands(data);
            compareOres(data);
            compareTicks(Path.of(args[0]));
            if (data.read() != -1 || commands != 700 || queries != 660 || targets != 264)
                throw new AssertionError("incomplete order matrix");
            System.out.printf("OK commands=%d legal=%d filters=%d MinerAI=%d BlockIndexer=%d miningTicks=800%n",
                commands, legal, filters, targets, queries);
        }
    }
}
