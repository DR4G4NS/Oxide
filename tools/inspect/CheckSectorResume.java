import arc.Events;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.core.GameState;
import mindustry.core.Version;
import mindustry.game.*;
import mindustry.game.EventType.*;
import mindustry.gen.Groups;
import mindustry.io.*;

/** Compare sector slot restoration before play. The sector context,
 * WorldLoadEvent and SaveLoadEvent each have observable rule effects. */
public final class CheckSectorResume {
    public static void main(String[] args)throws Exception {
        var dir=Path.of(args[0]);
        CheckRoundState.init(dir);
        Vars.waves=new Waves();
        int cases=0,visits=0,enemyCores=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("revisits.bin"))))){
            while(in.available()>0){
                Vars.world.setGenerating(true);
                Groups.clear();
                // Keep one BlockIndexer. Each constructor registers a
                // persistent listener for both visits of every sector.
                Vars.state=new GameState();
                Vars.state.set(GameState.State.playing);
                Vars.world.tiles.fill();
                Vars.world.setGenerating(false);
                var sector=CheckCampaign.sector(in.readUTF());
                var source=in.readUTF();
                boolean hostile=in.readBoolean();
                var info=sector.info=new SectorInfo();
                info.waves=in.readBoolean();
                info.attack=in.readBoolean();
                info.wave=in.readInt();
                info.winWave=in.readInt();
                info.waveSpacing=123.25f;
                for(int pass=1;pass<=2;pass++){
                    var context=new SaveReadState(Vars.world.makeSectorContext(sector));
                    context.ruleString=source;
                    SaveIO.getSaveWriter().readRules(context);
                    var r=Vars.state.rules;
                    if(pass==1){
                        CheckCoreStorage.put(8,8,Blocks.coreShard,r.defaultTeam);
                        if(hostile){
                            CheckCoreStorage.put(32,32,Blocks.coreShard,r.waveTeam);
                            enemyCores++;
                        }
                    }
                    Events.fire(new WorldLoadEvent());
                    Events.fire(new SaveLoadEvent(false));
                    r.cloudColor=sector.planet.landCloudColor;
                    var rust=JsonIO.read(Rules.class,in.readUTF());
                    var jar=JsonIO.read(Rules.class,JsonIO.write(r));
                    for(var t:Team.all){
                        jar.teams.get(t);
                        rust.teams.get(t);
                    }
                    var label=sector.planet.name+"-"+sector.id+" variant="+(cases%4)+" visit="+pass;
                    CheckLiveRules.match(label,jar,rust);
                    int wave=in.readInt();
                    if(wave!=Vars.state.wave)throw new AssertionError(label+" wave="+Vars.state.wave);
                    if(pass==1){
                        info.prepare(sector);
                        source=JsonIO.write(r);
                    }
                    visits++;
                }
                cases++;
            }
        }
        System.out.println("OK sector resume build="+Version.buildString()+" cases="+cases+
            " visits="+visits+" enemyCores="+enemyCores);
    }
}
