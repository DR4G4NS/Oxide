import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.UnitTypes;
import mindustry.core.GameState;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Unit;

/** Exercise the actual automatic dispatch guard in Logic.update, including
 * zero or negative timers while an earlier wave remains on the map. */
public final class CheckWaveClock {
    public static void main(String[] args)throws Exception{
        CheckEditorTick.init();
        var state=Vars.state;
        var rules=state.rules;
        rules.spawns.clear();
        rules.waveSpacing=178.25f;
        rules.unitCap=20;
        int ticks=0,fired=0;
        Unit hostile=null;
        try(var in=new DataInputStream(Files.newInputStream(Path.of(args[0],"clock.bin")))){
            while(in.available()>0){
                int mode=in.readUnsignedByte();
                state.set((mode&1)!=0?GameState.State.paused:GameState.State.playing);
                state.gameOver=(mode&2)!=0;
                rules.waves=(mode&4)!=0;
                rules.waveTimer=(mode&8)!=0;
                rules.waitEnemies=(mode&16)!=0;
                rules.winWave=(mode&32)!=0?8:9;
                if(hostile==null && (mode&64)!=0)hostile=UnitTypes.dagger.spawn(Team.crux,160,208);
                state.wavetime=in.readFloat();
                state.wave=8;
                int expectedWave=in.readInt();
                float expectedTime=in.readFloat();
                Time.clear();
                Vars.logic.update();
                if(state.wave!=expectedWave || state.wavetime!=expectedTime ||
                   state.enemies!=((mode&64)==0?0:1))
                    throw new AssertionError("clock mode="+mode+" index="+ticks+" wave="+state.wave+
                        "/"+expectedWave+" time="+state.wavetime+"/"+expectedTime+" enemies="+state.enemies);
                ticks++;
                fired+=state.wave-8;
            }
        }
        System.out.println("OK wave clock build="+Version.buildString()+" ticks="+ticks+" dispatched="+fired);
    }
}
