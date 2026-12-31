import arc.Core;
import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.content.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.blocks.payloads.*;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.PayloadConveyor.PayloadConveyorBuild;
import static mindustry.logic.LUnitControl.*;

/** Inspect the original controller before its first update after a trip,
 * then move its clock through processor replacement and natural expiry. */
final class CheckPassengerOrders {
    static int samples, controlled, errors;
    static String label;

    static void command(Unit u, Building chip, LUnitControl action, double x, double y, double z){
        var exec=CheckLogicControl.executor(u);
        exec.thisv=CheckLogicControl.obj(chip);
        exec.privileged=true;
        var zero=CheckLogicControl.num(0);
        new LExecutor.UnitControlI(action, CheckLogicControl.num(x), CheckLogicControl.num(y),
            CheckLogicControl.num(z), zero, zero).run(exec);
    }

    static void compare(int tick,String field,Object rust,Object jar){
        if(!Objects.equals(rust,jar) && errors++<8)
            System.err.println(label+" tick="+tick+" "+field+" Oxide="+rust+" JAR="+jar);
    }

    static void sample(DataInputStream in,Unit u,int tick)throws Exception{
        samples++;
        var ai=u.controller() instanceof LogicAI active ? active : null;
        if(ai!=null)controlled++;
        var present=in.readBoolean();
        compare(tick,"controller",present,ai!=null);
        if(!present)return;
        if(ai==null)throw new AssertionError(label+" unexpected controller");
        compare(tick,"processor",in.readInt(),ai.controller.pos());
        compare(tick,"lease",in.readFloat(),ai.controlTimer);
        compare(tick,"approach",in.readBoolean(),ai.control==approach);
        compare(tick,"move",in.readBoolean(),ai.control==move);
        compare(tick,"x",in.readFloat(),ai.moveX);
        compare(tick,"y",in.readFloat(),ai.moveY);
        compare(tick,"radius",in.readFloat(),ai.moveRad);
        compare(tick,"boost",in.readBoolean(),ai.boost);
        compare(tick,"scan",in.readFloat(),ai.targetTimer);
        compare(tick,"aimX",in.readFloat(),ai.posTarget.x);
        compare(tick,"aimY",in.readFloat(),ai.posTarget.y);
        compare(tick,"trigger",in.readBoolean(),ai.shoot);
    }

    static void run(DataInputStream in,List<Runnable> pending)throws Exception{
        Groups.clear();
        Groups.unit.tree().clear();
        Time.clear();
        Time.time=275f;
        Time.setInternalTime(275);
        Time.delta=1f;
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var team=Team.sharded;
        var processor=Vars.world.tile(5,5);
        processor.setBlock(Blocks.microProcessor,team,0);
        var chip=processor.build;
        var type=Vars.content.unit(in.readShort());
        int route=in.readShort();
        boolean replace=in.readBoolean();
        boolean cold=in.readBoolean();
        byte[] raw=in.readNBytes(in.readUnsignedShort());
        int expected=in.readUnsignedByte();
        label=type+" via "+route+" replace="+replace+" native="+cold;
        var unit=type.create(team);
        unit.rotation=27f;
        unit.set(160,160);
        unit.add();
        int id=unit.id;
        var lane=Vars.world.tile(20,20);
        Unit carrier=null;
        if(route==0){
            carrier=UnitTypes.oct.create(team);
            carrier.set(160,160);
            carrier.add();
        }else{
            lane.setBlock(Vars.content.block(route),team,0);
            lane.build.updateProximity();
        }
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        command(unit,chip,replace?approach:move,13.5,21.25,4);
        command(unit,chip,target,31.125,7.5,1);
        command(unit,chip,boost,1,0,0);
        var ai=unit.controller();
        if(carrier==null)command(unit,chip,payEnter,0,0,0);
        else command(carrier,chip,payTake,1,0,0);
        for(var action:List.copyOf(pending))action.run();
        pending.clear();
        if(unit.isAdded() || !(ai instanceof LogicAI))throw new AssertionError(label+" could not board");
        var actual=new ByteArrayOutputStream();
        var cargo=carrier==null?lane.build.getPayload():((Payloadc)carrier).payloads().first();
        Payload.write(cargo,new Writes(new DataOutputStream(actual)));
        if(!Arrays.equals(raw,actual.toByteArray())){
            int diff=Arrays.mismatch(raw,actual.toByteArray());
            if(errors++<8)System.err.println(label+" held mismatch @"+diff+" Oxide="+
                HexFormat.of().formatHex(raw)+" JAR="+HexFormat.of().formatHex(actual.toByteArray()));
        }
        if(cold){
            var input=new DataInputStream(new ByteArrayInputStream(raw));
            UnitPayload loaded=Payload.read(new Reads(input));
            if(input.available()!=0 || loaded.unit.type!=type)throw new AssertionError(label+" native framing");
            unit=loaded.unit;
            ai=unit.controller();
            if(carrier==null)((PayloadConveyorBuild)lane.build).item=loaded;
            else ((Payloadc)carrier).payloads().set(0,loaded);
        }
        int ticks=0;
        while(ticks<120 && !unit.isAdded()){
            ticks++;
            Time.time++;
            Time.setInternalTime(Time.time);
            if(ticks==3 && replace){
                processor.setAir();
                processor.setBlock(Blocks.microProcessor,team,0);
            }
            if(carrier==null)((PayloadConveyorBuild)lane.build).update();
            else if(ticks==89 || ticks==90)command(carrier,chip,payDrop,0,0,0);
        }
        if(!unit.isAdded() || id==unit.id || ai!=unit.controller())
            throw new AssertionError(label+" release at "+ticks+" controller "+unit.controller());
        compare(0,"travel ticks",expected,ticks);
        sample(in,unit,0);
        for(int tick=1;tick<=601;tick++){
            if(unit.controller() instanceof LogicAI controller)controller.updateMovement();
            if(tick<=2 || (tick>=40 && tick<=42) || tick>=599)sample(in,unit,tick);
        }
    }

    static void check(Path dir)throws Exception{
        Vars.netServer=new mindustry.core.NetServer();
        var previous=Core.app;
        var pending=new ArrayList<Runnable>();
        Core.app=new arc.mock.MockApplication(){
            public void post(Runnable action){pending.add(action);}
        };
        int cases=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("logic-passengers.bin"))))){
            while(in.available()>0){
                run(in,pending);
                cases++;
            }
        }finally{Core.app=previous;}
        System.out.println("Logic passengers routes="+cases+" samples="+samples+" controlled="+controlled);
        if(cases!=168 || samples!=1512 || controlled!=756 || errors>0)
            throw new AssertionError("Logic passenger errors "+errors);
    }
}
