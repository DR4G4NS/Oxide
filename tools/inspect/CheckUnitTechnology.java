import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.type.UnitType;
import mindustry.world.blocks.payloads.UnitPayload;
import mindustry.world.blocks.units.Reconstructor.ReconstructorBuild;
import mindustry.world.blocks.units.UnitFactory;
import mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild;

/** Run the lifecycle in the local JAR and decode a second factory from
 * each Rust snapshot. The host owns technology, including in PvP. */
public final class CheckUnitTechnology {
    static int block, mode, factories, syncs, upgrades;
    static String phase;

    static void check(String name, int rust, int jar) {
        if (rust != jar) throw new AssertionError("block=" + block + " mode=" + mode
            + " " + phase + " " + name + " Rust=" + rust + " JAR=" + jar);
    }

    static Team scenario() {
        var rules = Vars.state.rules;
        rules.pvp = mode == 3;
        rules.bannedUnits.clear();
        rules.sector = mode == 0 ? null : CheckShipping.live;
        return mode < 2 ? Team.sharded : Team.crux;
    }

    static void research(UnitType unit, boolean unlocked, boolean banned) {
        if (unlocked) unit.quietUnlock();
        else unit.clearUnlock();
        if (banned) Vars.state.rules.bannedUnits.add(unit);
    }

    static void factory(DataInputStream input) throws Exception {
        Team team = scenario();
        int mask = input.readUnsignedByte(), ban = input.readUnsignedByte();
        var spec = (UnitFactory)Vars.content.block(block);
        var plans = spec.plans;
        for (int i = 0; i < plans.size; i++)
            research(plans.get(i).unit, (mask & (1 << i)) != 0, ban == 2 || ban == 1 && i == 0);
        var site = Vars.world.tile(12, 12);
        var observer = Vars.world.tile(28, 28);
        site.setAir();
        observer.setAir();
        site.setBlock(spec, team, 0);
        observer.setBlock(spec, team, 0);
        var build = (UnitFactoryBuild)site.build;
        var replica = (UnitFactoryBuild)observer.build;
        for (int step = 0; step < 4; step++) {
            phase = "mask=" + mask + " ban=" + ban + " step=" + step;
            if (step == 2) {
                Vars.state.rules.bannedUnits.clear();
                for (var plan : plans) plan.unit.quietUnlock();
            }
            if (step == 3) build.configured(null, plans.peek().unit);
            if (step != 0) build.updateTile();
            check("plan", input.readShort(), build.currentPlan);
            var body = input.readNBytes(input.readUnsignedShort());
            var buf = new DataInputStream(new ByteArrayInputStream(body));
            replica.readSync(Reads.get(buf), replica.version());
            check("unread sync", buf.available(), 0);
            check("client plan", replica.currentPlan, build.currentPlan);
            check("team", replica.team.id, team.id);
            syncs++;
        }
        factories++;
    }

    static void upgrade(DataInputStream input) throws Exception {
        Team team = scenario();
        var passenger = Vars.content.unit(input.readUnsignedByte());
        var product = Vars.content.unit(input.readUnsignedByte());
        boolean unlocked = input.readBoolean();
        int bans = input.readUnsignedByte();
        phase = passenger.name + " -> " + product.name + " unlock=" + unlocked + " bans=" + bans;
        research(product, unlocked, (bans & 2) != 0);
        if ((bans & 1) != 0) Vars.state.rules.bannedUnits.add(passenger);
        var tile = Vars.world.tile(12, 12);
        tile.setAir();
        tile.setBlock(Vars.content.block(block), team, 0);
        var build = (ReconstructorBuild)tile.build;
        var unit = passenger.create(team);
        unit.set(build);
        var cargo = new UnitPayload(unit);
        check("upgrade", product.id, build.upgrade(passenger).id);
        check("transport", input.readUnsignedByte(), build.acceptPayload(build, cargo) ? 1 : 0);
        check("control", input.readUnsignedByte(), build.acceptUnitPayload(unit) ? 1 : 0);
        build.payload = cargo;
        check("held", input.readUnsignedByte(), build.constructing() ? 1 : 0);
        upgrades++;
    }

    public static void main(String[] args) throws Exception {
        var folder = Path.of(args[0]);
        CheckRoundState.init(folder);
        CheckShipping.init();
        try (var data = new DataInputStream(new BufferedInputStream(
                Files.newInputStream(folder.resolve("unit-tech.bin"))))) {
            while (data.available() > 0) {
                block = data.readUnsignedShort();
                mode = data.readUnsignedByte();
                if (Vars.content.block(block) instanceof UnitFactory) factory(data);
                else upgrade(data);
            }
        }
        System.out.println("OK unit technology build=" + Version.buildString()
            + " factories=" + factories + " syncs=" + syncs + " upgrades=" + upgrades);
    }
}
