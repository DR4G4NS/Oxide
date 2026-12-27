import java.io.*;
import java.nio.file.*;
import java.util.zip.InflaterInputStream;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.net.NetworkIO;

public final class CheckFogSave {
    static void inspect(String source) throws Exception {
        if(!Vars.state.rules.fog || !Vars.state.rules.staticFog || !Vars.state.rules.pvp ||
            Vars.world.width()!=144 || Vars.world.height()!=144)
            throw new AssertionError("missing rules or dimensions in "+source);
        for(int id:new int[]{1,2}){
            var team=Team.get(id);
            int own=id==1?26:109;
            int other=id==1?109:26;
            if(!Vars.fogControl.isDiscovered(team,own,72)
                || Vars.fogControl.isDiscovered(team,other,72)
                || Vars.fogControl.isVisibleTile(team,own,72)
                || Vars.fogControl.isDiscovered(team,72,72)){
                throw new AssertionError("incorrect team "+id+" exploration in "+source);
            }
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckWorldSave.setup(Path.of(args[0]));
        Vars.fogControl=new FogControl();
        Vars.netClient=new NetClient();
        CheckWorldSave.load(Path.of(args[0],"scouts.msav"));
        inspect("save");
        Vars.fogControl.resetFog();
        try(var input=new InflaterInputStream(Files.newInputStream(Path.of(args[0],"scouts.net")))){
            NetworkIO.loadWorld(input);
        }
        inspect("join");
        System.out.println("OK fog persistence build="+Version.buildString()+" teams=2 MSAV and NetworkIO");
    }
}
