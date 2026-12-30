import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.gen.*;
import mindustry.core.Version;
import mindustry.logic.*;

/** Compare the complete world-processor program at every mutation,
 * including writes to a dead but still registered entity. */
final class CheckFlightProperties {
    final CheckFallingEffects trace=new CheckFallingEffects();
    int cases,deaths,active,removals;

    void scenario(DataInputStream in,Path dir)throws Exception{
        int kind=in.readShort(),mode=in.readUnsignedByte();
        int id=trace.net.uid=in.readInt();
        String label="properties-"+Version.buildString()+"-"+kind+"-"+mode;
        Time.clear();
        Time.time=0;
        Time.delta=1;
        CheckWorldSave.load(dir.resolve(label+".msav"));
        var u=Groups.unit.getByID(id);
        var chip=Vars.world.build(14,14);
        boolean killed=mode==0 || mode==4 || mode==6 || mode==12;
        if(u==null || u.type.id!=kind || (u.health>0)!=(killed || mode>=8 && mode!=13) || chip==null || chip.block!=Blocks.worldProcessor)
            throw new AssertionError(label+" setup");
        if(killed)u.killed();
        var original=Vars.net;
        try{
            Vars.net=trace.net;
            for(int tick=0;tick<=70;tick++){
                trace.where=label+" t="+tick;
                trace.net.sequence=0;
                if(tick>0)Time.update();
                Time.time=tick;
                Vars.state.updateId++;
                Vars.state.teams.updateTeamStats();
                if(tick>0 && u.isAdded())u.update();
                var code=in.readUTF();
                if(!code.isEmpty()){
                    var e=new LExecutor();
                    e.team=chip.team;
                    e.privileged=true;
                    e.load(LAssembler.assemble(code,true));
                    e.thisv.setconst(chip);
                    e.optionalVar("plane").setobj(u);
                    if(e.instructions.length!=code.lines().count())throw new AssertionError(trace.where+" code");
                    for(int i=0;i<e.instructions.length;i++)e.runOnce();
                }
                int events=trace.net.sequence;
                if(events==1 || events==12)deaths++;
                if(events==2 || events==12)removals++;
                if(u.isAdded() && !u.dead && u.health>0)active++;
                trace.check("events",in.readUnsignedByte(),events);
                boolean added=in.readBoolean();
                trace.check("present",added?1:0,u.isAdded()?1:0);
                if(!added)continue;
                trace.check("dead",in.readBoolean()?1:0,u.dead?1:0);
                trace.check("team",in.readUnsignedByte(),u.team.id);
                trace.check("health",in.readFloat(),u.health);
                trace.check("shield",in.readFloat(),u.shield);
                trace.check("elevation",in.readFloat(),u.elevation);
                trace.check("x",in.readFloat(),u.x);
                trace.check("y",in.readFloat(),u.y);
                trace.check("rotation",in.readFloat(),u.rotation);
                trace.check("vx",in.readFloat(),u.vel.x);
                trace.check("vy",in.readFloat(),u.vel.y);
                trace.check("flag",in.readFloat(),u.flag);
                trace.check("speed",in.readFloat(),u.speedMultiplier());
                trace.check("reload",in.readFloat(),u.reloadMultiplier());
                trace.check("armor",in.readFloat(),u.armorOverride());
                trace.check("burning",in.readFloat(),u.getDuration(StatusEffects.burning));
                trace.check("overclock",in.readFloat(),u.getDuration(StatusEffects.overclock));
                trace.check("wet",in.readFloat(),u.getDuration(StatusEffects.wet));
                trace.check("item",in.readShort(),u.stack.item.id);
                trace.check("amount",in.readInt(),u.stack.amount);
            }
        }finally{Vars.net=original;}
        if(u.isAdded())throw new AssertionError(label+" no impact");
        cases++;
    }

    void run(Path dir)throws Exception{
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("properties-"+Version.buildString()+".bin"))))){
            while(in.available()>0)scenario(in,dir);
        }
        System.out.println("Flight properties cases="+cases+" deaths="+deaths+" active="+active+" retired="+removals);
        boolean legacy=Version.buildString().equals("160.5");
        if(cases!=96 || removals!=96 || deaths!=(legacy?58:63) || active!=(legacy?324:156) || !trace.errors.isEmpty())
            throw new AssertionError(trace.errors);
    }
}
