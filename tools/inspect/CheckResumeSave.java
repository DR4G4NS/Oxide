import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.*;
import mindustry.io.SaveIO;

/** The official loader reads a running match, changes it and saves back to Rust. */
public final class CheckResumeSave {
    public static void main(String[] args)throws Exception{
        Version.init();
        var dir=Path.of(args[0]);
        CheckWorldSave.setup(dir);
        Vars.mods=new mindustry.mod.Mods();
        // The same saved tick must work at startup and between matches.
        for(double timer : new double[]{0,1500.125}){
            Time.setInternalTime(timer);
            CheckWorldSave.load(dir.resolve("resume.msav"));
            if(Time.getInternalTime()!=timer || Time.time!=(float)timer || Vars.state.tick!=1061.75)
                throw new IOException("native clock load "+timer+" -> "+Time.getInternalTime());
        }
        var state=Vars.state;
        var stats=state.stats;
        var core=Team.sharded.core();
        var copper=Vars.content.item(0);
        if(state.wave!=17 || state.wavetime!=245.25f || state.tick!=1061.75 || state.rules.mode()!=Gamemode.sandbox)
            throw new IOException("round="+state.wave+" remaining="+state.wavetime+" tick="+state.tick+" mode="+state.rules.mode());
        if(core==null || core.items.get(copper)!=437 || core.items.get(Vars.content.item(1))!=88)
            throw new IOException("core inventory "+(core==null?"missing":core.items));
        if(stats.enemyUnitsDestroyed!=27 || stats.wavesLasted!=16 || stats.buildingsBuilt!=7 ||
            stats.buildingsDeconstructed!=3 || stats.buildingsDestroyed!=1 || stats.unitsCreated!=9 ||
            stats.placedBlockCount.get(Vars.content.block(218),0)!=4 ||
            stats.placedBlockCount.get(Vars.content.block(220),0)!=2 ||
            stats.destroyedBlockCount.get(Vars.content.block(339),0)!=3 ||
            stats.coreItemCount.get(Vars.content.item(2),0)!=438 ||
            stats.coreItemCount.get(Vars.content.item(10),0)!=72)
            throw new IOException("statistics "+mindustry.io.JsonIO.write(stats));
        state.wave++;
        state.tick+=195.5;
        state.wavetime=76.125f;
        core.items.remove(copper,138);
        stats.wavesLasted++;
        stats.unitsCreated++;
        stats.placedBlockCount.increment(Vars.content.block(218),2);
        stats.coreItemCount.increment(Vars.content.item(2),7);
        SaveIO.write(new arc.files.Fi(dir.resolve("resume-official.msav").toFile()));
        System.out.println("OK resume build="+Version.buildString()+" wave=18 tick=1257.25 countdown=76.125 copper=299 counters=11 clocks=2");
    }
}
