import arc.Core;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.blocks.defense.Door.DoorBuild;
import mindustry.world.blocks.payloads.UnitPayload;

/** Run the official dump predicate through the last client guard. Inserting
 * neighbours into the unit quadtree exercises the actual hitbox intersection. */
public final class CheckPayloadDump {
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
        Groups.resize(-80f, -80f, 480f, 480f);
        Vars.indexer = new BlockIndexer();
        Vars.controlPath = new ControlPathfinder();
        Vars.pathfinder = new Pathfinder();
        Vars.world.resize(40, 40).fill();
        Vars.world.beginMapLoad();
        Vars.state.rules.unitCapVariable = false;
        Vars.net.setClientConnected();
    }

    @SuppressWarnings("unchecked")
    static void checkDumps(Path dir) throws Exception {
        try (var in = new DataInputStream(Files.newInputStream(dir.resolve("unit-dumps.bin")))) {
            int errors = 0, allowed = 0;
            int sites = in.readInt();
            for (int i = 0; i < sites; i++) {
                var tile = Vars.world.tile(in.readInt());
                tile.setFloor(Vars.content.block(in.readShort()).asFloor());
                tile.setBlock(Vars.content.block(in.readShort()), Team.sharded, 0);
                tile.data = in.readByte();
                boolean open = in.readBoolean();
                if (tile.build instanceof DoorBuild door) door.open = open;
            }
            int cases = in.readInt();
            for (int i = 0; i < cases; i++) {
                var unit = Vars.content.unit(in.readShort()).create(Team.sharded);
                unit.set(in.readFloat(), in.readFloat());
                unit.rotation(in.readFloat());
                unit.elevation(in.readFloat());
                Vars.state.rules.unitCap = in.readInt();
                Vars.state.rules.bannedUnits.clear();
                if (in.readBoolean()) Vars.state.rules.bannedUnits.add(unit.type);
                Groups.unit.clear();
                Groups.unit.tree().clear();
                int otherId = in.readShort();
                float dx = in.readFloat(), dy = in.readFloat(), elevation = in.readFloat();
                if (otherId >= 0) {
                    var other = Vars.content.unit(otherId).create(Team.crux);
                    other.set(unit.x + dx, unit.y + dy);
                    other.elevation(elevation);
                    Groups.unit.add(other);
                    Groups.unit.tree().insert(other);
                }
                boolean rust = in.readBoolean();
                boolean official = new UnitPayload(unit).dump();
                if (official) allowed++;
                if (rust != official) {
                    if (errors++ < 18) System.err.printf(
                        "case=%d type=%s at=(%.2f,%.2f) rot=%.1f elev=%.3f other=%d(%.2f,%.2f,%.3f) cap=%d bans=%d Oxide=%b JAR=%b%n",
                        i, unit.type.name, unit.x, unit.y, unit.rotation, unit.elevation,
                        otherId, dx, dy, elevation, Vars.state.rules.unitCap,
                        Vars.state.rules.bannedUnits.size, rust, official);
                }
            }
            if (in.read() != -1 || errors != 0 || cases < 1000 || allowed == 0 || allowed == cases) {
                throw new AssertionError("UnitPayload.dump cases=" + cases + " allowed=" + allowed + " errors=" + errors);
            }
            System.out.println("OK UnitPayload.dump cases=" + cases + " allowed=" + allowed);
        }
    }

    @SuppressWarnings("unchecked")
    static void checkCarrier() {
        Vars.state.rules.unitCap = 0;
        Vars.state.rules.bannedUnits.clear();
        var carrier = Vars.content.unit(52).create(Team.sharded);
        var holder = (Payloadc)carrier;
        var passenger = new UnitPayload(Vars.content.unit(0).create(Team.sharded));
        Groups.unit.clear();
        Groups.unit.tree().clear();
        carrier.set(48f, 80f);
        if (holder.dropUnit(passenger)) throw new AssertionError("unit dropped through wall");
        carrier.set(160f, 80f);
        if (!holder.dropUnit(passenger)) throw new AssertionError("passenger counted twice");
        for (int i = 0; i < 2; i++) {
            var heavy = Vars.content.unit(3).create(Team.crux);
            heavy.set(carrier);
            Groups.unit.add(heavy);
            Groups.unit.tree().insert(heavy);
            if (holder.dropUnit(passenger) != (i == 0)) throw new AssertionError("large unit overlap");
        }
        System.out.println("OK PayloadComp.dropUnit wall, full cap and crowding");
    }

    public static void main(String[] args) throws Exception {
        init();
        checkDumps(Path.of(args[0]));
        checkCarrier();
    }
}
