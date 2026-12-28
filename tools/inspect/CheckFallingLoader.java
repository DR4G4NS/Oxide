import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.types.CargoAI;
import mindustry.core.Version;
import mindustry.entities.EntityCollisions;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.units.UnitCargoLoader.UnitTransportSourceBuild;

/** Observe the real loader and CargoAI on both sides of the MSAV boundary. */
public final class CheckFallingLoader {
    static int ticks,retained,loads,delivered,removed;

    static void run(Path dir,int mode)throws Exception {
        Time.clear();
        Time.time=0;
        CheckWorldSave.load(dir.resolve("loader-"+mode+".msav"));
        var home=(UnitTransportSourceBuild)Vars.world.build(12,12);
        var pad=Vars.world.build(17,12);
        var item=Vars.content.item(1);
        var u=Groups.unit.index(0);
        home.updateTile();
        if(home.unit!=u||!(u.controller() instanceof CargoAI)||((BuildingTetherc)u).building()!=home)
            throw new AssertionError("missing Manifold binding "+mode);
        if(mode==0||mode>=6){
            u.health=-11.5f;
            u.killed();
        }
        try(var in=new DataInputStream(new BufferedInputStream(
                Files.newInputStream(dir.resolve("loader-"+mode+".bin"))))){
            for(int t=0;t<60;t++){
                CheckFallingSave.context="loader mode="+mode+" t="+t;
                if(t==11 && mode>=4){
                    if(mode%2==0){
                        var tile=home.tile;
                        tile.setAir();
                        tile.setBlock(Vars.content.block(281),Team.sharded,0);
                        home=(UnitTransportSourceBuild)tile.build;
                    }else home.changeTeam(Team.crux);
                }
                if(t>0){
                    Time.time=1000f+t;
                    Vars.state.updateId++;
                    Vars.state.teams.updateTeamStats();
                    int stock=home.items.get(item),received=pad.items.get(item);
                    CheckFallingSave.step();
                    home.updateTile();
                    if(home.unit==u)retained++;
                    loads+=stock-home.items.get(item);
                    delivered+=pad.items.get(item)-received;
                    ticks++;
                }
                CheckFallingSave.check("population",in.readUnsignedShort(),Groups.unit.size());
                CheckFallingSave.check("kills",in.readInt(),Vars.state.stats.enemyUnitsDestroyed);
                for(var unit:Groups.unit.copy())CheckFallingSave.body(in,unit);
                CheckFallingSave.sync(in);
                CheckFallingSave.check("loader",in.readInt(),home.unit==null?-1:home.unit.id);
                CheckFallingSave.check("stock",in.readInt(),home.items.get(item));
                CheckFallingSave.check("pad",in.readInt(),pad.items.get(item));
                if(!u.isAdded()){
                    if(t==11)removed++;
                    break;
                }
            }
            if(u.isAdded()||in.read()!=-1)throw new AssertionError("incomplete loader "+mode);
        }
    }
    public static void main(String[] args)throws Exception {
        var dir=Path.of(args[0]);
        Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods=new mindustry.mod.Mods();
        Vars.collisions=new EntityCollisions();
        for(int mode=0;mode<8;mode++)run(dir,mode);
        System.out.println("OK falling loader build="+Version.buildString()+" cases=8 ticks="+ticks+
            " bodies="+CheckFallingSave.bodies+" syncs="+CheckFallingSave.replicated+
            " removed="+removed+" retained="+retained+" loaded="+loads+" delivered="+delivered);
    }
}
