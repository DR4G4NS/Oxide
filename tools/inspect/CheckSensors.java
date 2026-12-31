import arc.Core;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.ctype.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Compare numeric and object results using the official SenseI implementation. */
public final class CheckSensors {
    static Object target(String kind, int id) {
        switch (kind) {
            case "entity": {
                var unit = Vars.content.unit(id).create(Team.sharded);
                if (!(unit instanceof BlockUnitc)) unit.add();
                unit.set(82f,132f);
                unit.vel.set(1.5f,-2.75f);
                unit.health = 75f;
                unit.shield = 25.5f;
                unit.rotation = 112.5f;
                unit.flag = 987.125;
                unit.elevation = 0.25f;
                unit.stack.set(Items.lead, 3);
                unit.aimX = 26.5f;
                unit.aimY = 35f;
                return unit;
            }
            case "building": {
                var block = Vars.content.block(id);
                var tile = Vars.world.tile(14,14);
                arc.math.Mathf.rand.setSeed(1111);
                var build = block.newBuilding().create(block, Team.sharded);
                tile.build = build;
                build.tile = tile;
                build.set(tile.worldx() + block.offset, tile.worldy() + block.offset);
                if (block instanceof mindustry.world.blocks.units.UnitFactory) build.created();
                if (build instanceof CoreBuild core) core.storageCapacity = block.itemCapacity;
                if (build.items != null && block.itemCapacity > 0) {
                    build.items.set(Items.lead, 2);
                    build.items.set(Items.copper, 1);
                }
                if (build.liquids != null && block.liquidCapacity > 0) build.liquids.add(Liquids.water,1.25f);
                // Fixed pumps select their result only in updateTile. Zero
                // efficiency initializes that choice without generating liquid.
                if (block instanceof mindustry.world.blocks.production.SolidPump) {
                    build.efficiency = 0;
                    build.updateTile();
                }
                return build;
            }
            case "team": return Team.get(id);
            default: return Vars.content.getByID(ContentType.valueOf(kind), id);
        }
    }

    static String encode(LVar value, Object target) {
        if (!value.isobj) return "number " + value.numval;
        var obj = value.obj();
        if (obj == null) return "null";
        if (obj == target) return "self";
        if (obj instanceof Content c) return c.getContentType() + " " + c.id;
        if (obj instanceof Team team) return "team " + team.id;
        if (obj instanceof Building build) return "building " + build.pos();
        if (obj instanceof String s) return "string " + s;
        throw new AssertionError("Unhandled " + obj.getClass());
    }

    public static void main(String[] args) throws Exception {
        mindustry.core.Version.init();
        CheckLogicControl.init();
        Core.files = new arc.mock.MockFiles();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        var exec = CheckLogicControl.executor(null);
        exec.privileged=true;
        String previous = "";
        Object source = null;
        int checked = 0, differences = 0;
        try (var data = Files.newBufferedReader(Path.of(args[0], "logic-sensors-"+mindustry.core.Version.buildString()+".tsv"))) {
            for (String line; (line = data.readLine()) != null;) {
                String[] parts = line.split("\t",4);
                var key = parts[0] + " " + parts[1];
                if (!previous.equals(key)) {
                    if (source instanceof Unit u && !(u instanceof BlockUnitc)) u.remove();
                    source = target(parts[0], Integer.parseInt(parts[1]));
                    previous = key;
                }
                Object property = switch (parts[2]) {
                    case "copper" -> Items.copper;
                    case "lead" -> Items.lead;
                    case "water" -> Liquids.water;
                    default -> LAccess.valueOf(parts[2]);
                };
                var result = CheckLogicControl.num(-99999);
                new LExecutor.SenseI(CheckLogicControl.obj(source), result,
                    CheckLogicControl.obj(property)).run(exec);
                String jar = encode(result, source);
                String oxide = parts[3];
                ++checked;
                if (jar.startsWith("number ") && oxide.startsWith("number ") &&
                    Double.compare(Double.parseDouble(oxide.substring(7)),result.numval) == 0) continue;
                if (!oxide.equals(jar)) {
                    if (++differences <= 30) System.err.println(key + "." + parts[2] + " Oxide=" + oxide + " JAR=" + jar);
                }
            }
        }
        if (differences != 0 || checked != 91116)
            throw new AssertionError("sensor differences=" + differences + " checked=" + checked);
        System.out.println("OK LExecutor sensors=" + checked + " units=70 blocks=447 buildings=282 teams=256");
    }
}
