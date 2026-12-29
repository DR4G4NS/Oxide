import arc.Events;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.WaveSpawner;
import mindustry.ai.types.LogicAI;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.*;
import mindustry.world.meta.BlockFlag;

/** Exercise UnitLocateI and the read-only and controlling UnitControlI variants. */
public final class CheckLogicLocations {
    private static LVar value(Object object) { return CheckLogicControl.obj(object); }
    private static LVar num(String arg) {
        if ("true".equals(arg)) return CheckLogicControl.num(1);
        return CheckLogicControl.num(Double.parseDouble(arg));
    }
    private static String encode(LVar result) {
        if (result == null) return "-";
        if (!result.isobj) {
            double n = result.numval;
            return n == (int)n ? Integer.toString((int)n) : Double.toString(n);
        }
        if (result.obj() == null) return "null";
        if (result.obj() instanceof Block b) return "t" + b.id;
        if (result.obj() instanceof Building b) return "b" + b.pos();
        throw new AssertionError("Unexpected result " + result.obj());
    }

    private static String run(LExecutor exec, Unit unit, String[] s) {
        LVar x = null, y = null, found = null, building = null, kind = null, floor = null;
        if (s[0].equals("ulocate")) {
            x = value(null);
            y = value(null);
            found = value(null);
            building = value(null);
            new LExecutor.UnitLocateI(LLocate.valueOf(s[1]), BlockFlag.valueOf(s[2]), num(s[3]),
                value(Vars.content.item(s[4].substring(1))), x, y, found, building).run(exec);
        } else if (s[1].equals("within")) {
            found = value(null);
            new LExecutor.UnitControlI(LUnitControl.within, num(s[2]), num(s[3]), num(s[4]), found, num("0")).run(exec);
        } else if (s[1].equals("getBlock")) {
            kind = value(null);
            building = value(null);
            floor = value(null);
            new LExecutor.UnitControlI(LUnitControl.getBlock, num(s[2]), num(s[3]), kind, building, floor).run(exec);
        } else if (s[1].equals("unbind")) {
            new LExecutor.UnitControlI(LUnitControl.unbind, num("0"), num("0"), num("0"), num("0"), num("0")).run(exec);
        } else throw new AssertionError(s[1]);
        return String.join(" ",encode(x),encode(y),encode(found),encode(building),encode(kind),encode(floor),
            Boolean.toString(unit.controller() instanceof LogicAI));
    }

    public static void main(String[] args) throws Exception {
        CheckLogicControl.init();
        Vars.spawner = new WaveSpawner();
        for (int y = 0; y < 32; ++y)
            for (int x = 0; x < 32; ++x) Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        int cases = 0, mismatches = 0;
        Unit unit = null;
        LExecutor exec = null;
        var damaged = new ArrayList<Building>();
        for (String line : Files.readAllLines(Path.of(args[0],"logic-locate.txt"))) {
            var parts = line.split("\t");
            var s = parts[0].split(" ");
            switch(s[0]) {
                case "overlay" -> {
                    int x = Integer.parseInt(s[1]), y = Integer.parseInt(s[2]);
                    Vars.world.tiles.set(x,y,new Tile(x,y,33,Integer.parseInt(s[3]),0));
                }
                case "build" -> {
                    int x = Integer.parseInt(s[1]), y = Integer.parseInt(s[2]);
                    var tile = Vars.world.tile(x,y);
                    var block = Vars.content.block(Integer.parseInt(s[3]));
                    tile.setBlock(block,Team.get(Integer.parseInt(s[4])),0);
                    tile.build.health = Float.parseFloat(s[5]);
                    if (tile.build.damaged()) damaged.add(tile.build);
                }
                case "unit" -> {
                    if (unit == null) {
                        Events.fire(new EventType.WorldLoadEvent());
                        for (var build : damaged) Vars.indexer.notifyHealthChanged(build);
                    } else unit.remove();
                    unit = Vars.content.unit(Integer.parseInt(s[1])).create(Team.sharded);
                    unit.set(Float.parseFloat(s[2])*8f,Float.parseFloat(s[3])*8f);
                    unit.add();
                    exec = CheckLogicControl.executor(unit);
                    exec.thisv = value(Vars.world.build(15,3));
                }
                default -> {
                    String jar = run(exec,unit,s);
                    if (!jar.equals(parts[1]) && ++mismatches <= 15)
                        System.err.printf("%s (%s,%s) %s Oxide=%s JAR=%s%n",
                            unit.type,unit.x,unit.y,parts[0],parts[1],jar);
                    ++cases;
                }
            }
        }
        if (mismatches > 0 || cases != 976) throw new AssertionError("mismatches=" + mismatches + " cases=" + cases);
        System.out.println("OK LExecutor locate and getBlock=" + cases + " unit types=4 positions=4");
    }
}
