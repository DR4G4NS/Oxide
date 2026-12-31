import arc.Events;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.content.Blocks;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.Tile;

/** Against live LogicAI and MinerComp, including concurrent movement and mining. */
public final class CheckLogicOrders {
    static final int[][] ores = {{12,13,167}, {13,10,168}, {19,10,167}, {9,10,174}};

    static void init() {
        CheckLogicControl.init();
        for (int y = 0; y < 32; ++y)
            for (int x = 0; x < 32; ++x) Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        for (int[] ore : ores) Vars.world.tiles.set(ore[0],ore[1],new Tile(ore[0],ore[1],33,ore[2],0));
        Vars.world.tile(2,2).setBlock(Blocks.microProcessor,Team.sharded,0);
        Events.fire(new EventType.WorldLoadEvent());
    }

    static LExecutor executor(int type) {
        Unit unit = Vars.content.unit(type).create(Team.sharded);
        unit.set(80f,80f);
        if (type==20) unit.id=1300;
        unit.add();
        var exec = CheckLogicControl.executor(unit);
        exec.thisv = CheckLogicControl.obj(Vars.world.build(2,2));
        return exec;
    }
    static void issue(LExecutor exec,String text) {
        var s = text.split(" ");
        new LExecutor.UnitControlI(LUnitControl.valueOf(s[0]),CheckLogicControl.num(Double.parseDouble(s[1])),
            CheckLogicControl.num(Double.parseDouble(s[2])),CheckLogicControl.num(Double.parseDouble(s[3])),
            CheckLogicControl.num(0),CheckLogicControl.num(0)).run(exec);
    }
    static void compare(String label, Object rust, Object jar) {
        if (!rust.equals(jar)) throw new AssertionError(label+" Oxide="+rust+" JAR="+jar);
    }
    static int checkOrders(Path dir) throws Exception {
        int checked = 0;
        try (var data = new DataInputStream(Files.newInputStream(dir.resolve("logic-actions.bin")))) {
            for (int n = 0; n < 12; ++n) {
                var exec = executor(data.readShort());
                var unit = (Unit)exec.unit.obj();
                for (int i = 0; i < 20; ++i) {
                    var command = data.readUTF();
                    issue(exec,command);
                    var ai = (LogicAI)unit.controller();
                    String prefix = unit.type + " " + command;
                    compare(prefix+" control",data.readUTF(),ai.control.name());
                    if (ai.control == LUnitControl.move || ai.control == LUnitControl.pathfind || ai.control == LUnitControl.approach) {
                        compare(prefix+" x",data.readFloat(),ai.moveX);
                        compare(prefix+" y",data.readFloat(),ai.moveY);
                    }
                    if (ai.control == LUnitControl.approach) compare(prefix+" radius",data.readFloat(),ai.moveRad);
                    compare(prefix+" mining",data.readInt(),unit.mineTile == null ? -1 : unit.mineTile.pos());
                    compare(prefix+" boost",data.readBoolean(),ai.boost);
                    compare(prefix+" aim",data.readBoolean(),ai.aimControl == LUnitControl.target);
                    if (ai.aimControl == LUnitControl.target) {
                        compare(prefix+" aimX",data.readFloat(),ai.posTarget.x);
                        compare(prefix+" aimY",data.readFloat(),ai.posTarget.y);
                        compare(prefix+" shoot",data.readBoolean(),ai.shoot);
                    }
                    checked++;
                }
                unit.remove();
            }
            if (data.read() != -1) throw new AssertionError("Trailing orders");
        }
        return checked;
    }

    static void flight(Path dir) throws Exception {
        try (var data = new DataInputStream(Files.newInputStream(dir.resolve("logic-flight.bin")))) {
            var exec = executor(20);
            var unit = (Unit)exec.unit.obj();
            issue(exec,"mine 13 10 0");
            issue(exec,"move 15 10 0");
            for (int tick=1;tick<=480;tick++) {
                Time.time=tick;
                unit.update();
                String label = "Mono tick " + tick;
                compare(label+" x",data.readFloat(),unit.x);
                compare(label+" y",data.readFloat(),unit.y);
                compare(label+" vx",data.readFloat(),unit.vel.x);
                compare(label+" vy",data.readFloat(),unit.vel.y);
                compare(label+" progress",data.readFloat(),unit.mineTimer);
                compare(label+" target",data.readInt(),unit.mineTile == null ? -1 : unit.mineTile.pos());
                compare(label+" delivered",data.readInt(),unit.stack.item.id == 1 ? unit.stack.amount : 0);
                Time.update();
            }
            if (data.read() != -1) throw new AssertionError("Trailing flight data");
            unit.remove();
        }
    }
    // A handoff releases the tile and plan. The partial work belongs
    // to MinerComp even when no tile is selected after the instruction.
    static void miningClock(){
        for(int kind : new int[]{0,20,21})for(String command : new String[]{"flag 8 0 0","move 100 200 0"}){
            var exec=executor(kind);
            var unit=(Unit)exec.unit.obj();
            unit.mineTile=Vars.world.tile(12,13);
            unit.mineTimer=42f;
            unit.addBuild(new mindustry.entities.units.BuildPlan(7,7,0,Blocks.copperWall));
            issue(exec,command);
            if(!(unit.controller() instanceof LogicAI)||unit.mineTile!=null||unit.buildPlan()!=null)
                throw new AssertionError("first takeover "+unit.type+" "+command);
            compare("takeover mining clock",42f,unit.mineTimer);
            issue(exec,"unbind 0 0 0");
            if(unit.controller() instanceof LogicAI)throw new AssertionError("unbind "+unit.type);
            compare("released mining clock",42f,unit.mineTimer);
            unit.remove();
        }
    }

    public static void main(String[] args) throws Exception {
        init();
        var dir=Path.of(args[0]);
        int count=checkOrders(dir);
        System.out.println("OK LogicAI simultaneous orders="+count);
        var nova=Vars.content.unit(5).create(Team.sharded);
        nova.set(80f,80f);
        nova.elevation=1;
        compare("Nova boost speed",1.1f,nova.speed());
        flight(dir);
        CheckLogicTargets.compare(dir);
        CheckBulletReferences.compare(dir);
        miningClock();
        CheckBombDrops.compare(dir);
        CheckControllerTurns.compare(dir);
        CheckLogicHarvest.compare(dir);
        CheckBulletReferences.limits(dir);
        System.out.println("OK LogicAI flight+mining ticks=480");
    }
}
