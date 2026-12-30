import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.gen.Groups;
import mindustry.world.blocks.payloads.UnitPayload;
import mindustry.world.blocks.payloads.PayloadConveyor.PayloadConveyorBuild;

/** payEnter removes a group member until the line discharges. Only
 * normalize the allocator ID after removal and before the unit is added. */
final class CheckFallingEntry {
    final CheckFallingFreight check;
    int cases, held, returned, selections, nativeRides;
    CheckFallingEntry(CheckFallingFreight check){this.check=check;}

    void run(DataInputStream in,Path dir)throws Exception{
        int kind=in.readShort(),mode=in.readUnsignedByte(),id=in.readInt();
        String label="airlift-"+kind+"-"+mode;
        Time.clear();
        Time.time=0;
        Time.delta=1;
        CheckWorldSave.load(dir.resolve(label+".msav"));
        var actor=Groups.unit.getByID(id);
        var processor=Vars.world.build(14,14);
        var lane=(PayloadConveyorBuild)Vars.world.build(15,20);
        if(actor==null || actor.type.id!=kind || processor==null || lane==null ||
                (actor.health>0)!=(mode==2))throw new AssertionError(label+" setup");
        lane.updateProximity();
        if(mode==2)actor.killed();
        // The server posts the ID change after the control-select call.
        // LogicAI's wobble uses the final decimal digit of the identifier.
        int start=in.readInt();
        // Match the Rust cursor before executing payEnter. A fresh
        // LogicAI allocates its coordinate target before the posted ID.
        mindustry.entities.EntityGroup.checkNextId(start-1);
        // MSAV omits the passenger ID. Two buildings allocate IDs first.
        // Pick a new range in this JVM with the same flight phase as a
        // fresh Rust world. Check both identities through the final tick.
        int coldID=start+300-start%10;
        int rustID=id, jarID=id;
        boolean boarded=false;
        for(int tick=0;tick<=110;tick++){
            check.where=label+" t="+tick;
            boolean reload=mode==3 && tick==9;
            if(reload){
                if(!boarded)throw new AssertionError(label+" did not board before save");
                mindustry.entities.EntityGroup.checkNextId(coldID-3);
                CheckWorldSave.load(dir.resolve(label+".ride.msav"));
                processor=Vars.world.build(14,14);
                lane=(PayloadConveyorBuild)Vars.world.build(15,20);
                lane.updateProximity();
                if(Groups.unit.size()!=0 || !(lane.getPayload() instanceof UnitPayload payload))
                    throw new AssertionError(label+" native occupant");
                actor=payload.unit;
                if(actor.type.id!=kind || actor.health>0 || actor.isAdded())
                    throw new AssertionError(label+" native identity");
                nativeRides++;
            }
            if(tick>0)Time.update();
            Time.time=275f+tick;
            Time.setInternalTime(Time.time);
            Vars.state.updateId++;
            Vars.state.teams.updateTeamStats();
            if(tick>0 && actor.isAdded())actor.update();
            var app=Core.app;
            var pending=new ArrayList<Runnable>();
            try{
                Core.app=new arc.mock.MockApplication(){
                    public void post(Runnable r){pending.add(r);}
                };
                check.act(in,actor,processor);
            }finally{Core.app=app;}
            for(var event:pending)event.run();
            arc.math.Mathf.rand.setSeed(6510+tick);
            lane.update();
            var cargo=lane.getPayload();
            boolean riding=cargo instanceof UnitPayload p && p.unit==actor;
            if(riding && actor.isAdded() || Groups.unit.size()!=(actor.isAdded()?1:0))
                throw new AssertionError(check.where+" duplicate occupant");
            if(riding)held++;
            else if(boarded && actor.isAdded())returned++;
            int state=in.readUnsignedByte();
            check.compare("state",state,riding?2:actor.isAdded()?1:0);
            if(state>0){
                int current=in.readInt();
                if(riding && (!boarded || reload)){
                    if(!reload && (actor.id==id || current==id))check.compare("new ID",true,false);
                    if(!reload){
                        check.compare("reserved ID",current,start+1);
                        check.compare("allocated ID",current,actor.id);
                    }else{
                        check.compare("cold allocator",actor.id,coldID);
                        check.compare("cold wobble phase",current%10,actor.id%10);
                    }
                    rustID=current;
                    jarID=actor.id;
                }
                check.compare("Rust ID",current,rustID);
                check.compare("JAR ID",actor.id,jarID);
                check.compare("control",in.readBoolean(),actor.controller() instanceof LogicAI);
                check.compare("health",in.readFloat(),actor.health);
                check.compare("elevation",in.readFloat(),actor.elevation);
                check.compare("x",in.readFloat(),actor.x);
                check.compare("y",in.readFloat(),actor.y);
                check.compare("vx",in.readFloat(),actor.vel.x);
                check.compare("vy",in.readFloat(),actor.vel.y);
                check.compare("rotation",in.readFloat(),actor.rotation);
            }
            if(riding&&!boarded){
                boarded=true;
                selections++;
            }
        }
        if(actor.isAdded()||lane.getPayload()!=null) throw new AssertionError(label+" no impact");
        cases++;
    }

    void checkAll(Path dir)throws Exception{
        Vars.netServer=new mindustry.core.NetServer();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("airlift.bin"))))){
            while(in.available()>0)run(in,dir);
        }
        System.out.println("Falling entries cases="+cases+" selections="+selections+
            " cold="+nativeRides+" held="+held+" returned="+returned+" calls="+check.calls);
        if(cases!=52 || selections!=39 || nativeRides!=13 || held!=1194 || returned!=1755 ||
           check.calls!=39 || !check.errors.isEmpty())throw new AssertionError(check.errors);
    }
}
