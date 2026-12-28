import arc.Core;
import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.logic.*;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;

/** Check variable properties through the real sync handler, SenseI, SetPropI and save writer. */
public final class CheckLogicAccess {
    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        Core.files = new arc.mock.MockFiles();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        int failed=0;
        try(var data=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"access.bin"))))){
            for(var field:LAccess.all){
                var tile=Vars.world.tile(10,10);
                tile.setBlock(Blocks.air);
                tile.setBlock(Blocks.worldProcessor,Team.sharded,0);
                var build=(LogicBuild)tile.build;
                build.updateCode(data.readUTF());
                byte[] raw=data.readNBytes(data.readInt());
                var packet=new mindustry.gen.SyncVariableCallPacket();
                var stream=new DataInputStream(new ByteArrayInputStream(raw));
                packet.read(Reads.get(stream),raw.length);
                packet.handled();
                var variable=build.executor.optionalVar("health");
                if(stream.read()!=-1 || packet.building!=build || variable==null || variable.id!=packet.variable)
                    throw new AssertionError("sync ID "+field);
                packet.handleClient();
                if(!variable.isobj || variable.objval!=field)throw new AssertionError("sync object "+field);
                variable.setobj(null);
                Time.delta=1;
                build.updateConsumption();
                for(int tick=0;tick<120;tick++)build.updateTile();
                if(!variable.isobj || variable.objval!=field || build.health!=37f)
                    throw new AssertionError(field+" value="+variable.objval+" health="+build.health);
                byte[] tail=data.readNBytes(data.readInt());
                try{
                    CheckProcessors.compare(field.name(),tail,build);
                }catch(AssertionError error){
                    if(failed++<8)System.err.println(error.getMessage());
                }
                String message=data.readUTF();
                if(!message.contentEquals(build.executor.textBuffer)) throw new AssertionError(field+" printed "+build.executor.textBuffer);
            }
            if(data.read()!=-1) throw new AssertionError("unexpected properties");
        }
        if(failed!=0)throw new AssertionError(failed+" property mismatches");
        System.out.println("OK logic properties build="+Version.buildString()+" access="+LAccess.all.length+" sync="+LAccess.all.length+" sensors="+(5*LAccess.all.length));
    }
}
