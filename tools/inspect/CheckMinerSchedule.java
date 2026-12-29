import arc.Events;
import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.ai.types.*;
import mindustry.game.*;
import mindustry.gen.Groups;

/** The two scans are offset when CommandAI creates its mining controller. */
final class CheckMinerSchedule {
    static void run(String folder)throws Exception{
        var delegate=CommandAI.class.getDeclaredField("commandController");
        delegate.setAccessible(true);
        int changes=0,first=1000,last=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(folder,"miner-scans.bin"))))){
            for(int seed=1;seed<=8;seed++){
                Groups.init();
                var core=CheckMinerFlight.arena(40,-1);
                int[] ores={167,168,171,172};
                for(int x=0;x<4;x++)Vars.world.tile(x,0).setOverlay(Vars.content.block(ores[x]));
                Events.fire(new EventType.WorldLoadEvent());
                Vars.unitPhysics=new mindustry.async.PhysicsProcess();
                Time.time=1000f;
                var u=Vars.content.unit(7).create(Team.sharded);
                u.set(0,0);
                u.id=88;
                u.elevation=1f;
                u.add();
                var ai=u.command();
                ai.command(UnitCommand.mineCommand);
                ai.disableStance(UnitStance.mineAuto);
                var copper=Vars.content.item(0);
                var titanium=Vars.content.item(6);
                ai.setStance(ItemUnitStance.getByItem(copper));
                ai.setStance(ItemUnitStance.getByItem(titanium));
                core.items.set(copper,0);
                core.items.set(titanium,1);
                int previous=0;
                for(int t=0;t<=480;t++){
                    Time.delta=1;
                    Time.time=1000+t;
                    Groups.unit.updatePhysics();
                    Vars.state.teams.updateTeamStats();
                    if(t==1)core.items.set(copper,100);
                    if(t==241)core.items.set(copper,0);
                    if(t==0)Mathf.rand.setSeed(seed);
                    u.update();
                    var miner=(MinerAI)delegate.get(ai);
                    int selected=miner.targetItem==null?-1:miner.targetItem.id;
                    int rust=in.readByte();
                    if(selected!=rust)throw new AssertionError("seed="+seed+" tick="+t+" Rust="+rust+" JAR="+selected);
                    if(selected!=previous){
                        first=Math.min(first,t);
                        last=Math.max(last,t);
                        previous=selected;
                        changes++;
                    }
                }
            }
            if(in.read()!=-1||changes!=16)throw new AssertionError("incomplete scans "+changes);
        }
        System.out.println("Miner scans ticks=3848 changes="+changes+" first="+first+" last="+last);
    }
}
