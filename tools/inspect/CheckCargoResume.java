import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.UnitCommand;
import mindustry.ai.types.CommandAI;
import mindustry.core.GameState;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.payloads.UnitPayload;

/** A single stop keeps its transfer direction until another destination
 * is queued. Compare two Rust reopens to one uninterrupted JAR run. */
final class CheckCargoResume {
    static void run(String dir) throws Exception {
        var cooldown=CommandAI.class.getDeclaredField("payloadPickupCooldown");
        cooldown.setAccessible(true);
        int ticks=0,aboard=0;
        try(var in=new DataInputStream(Files.newInputStream(Path.of(dir,"cargo-restart.bin")))){
            while(in.available()>0){
                Vars.state=new GameState();
                Vars.state.rules.unitCap=1000;
                Groups.init();
                Groups.resize(-250,-250,820,820);
                Vars.unitPhysics=new mindustry.async.PhysicsProcess();
                var ship=Vars.content.unit(in.readShort()).create(Team.sharded);
                boolean unload=in.readBoolean();
                ship.id=in.readInt();
                ship.set(128f,128f);
                ship.rotation=0f;
                var ai=ship.command();
                ai.command(UnitCommand.loopPayloadCommand);
                var pay=(Payloadc)ship;
                var passenger=Vars.content.unit(0).create(Team.sharded);
                passenger.set(128f,128f);
                if(unload)pay.addPayload(new UnitPayload(passenger));
                else passenger.add();
                for(int t=0;t<=120;t++){
                    Time.delta=1f;
                    Time.update();
                    Time.time=1001f+t;
                    Vars.state.teams.updateTeamStats();
                    ship.update();
                    int carried=in.readUnsignedByte(),live=in.readUnsignedByte();
                    float wait=in.readFloat();
                    if(pay.payloads().size!=carried || Groups.unit.size()!=live ||
                       !ai.commandQueue.isEmpty() || cooldown.getFloat(ai)!=wait)
                        throw new AssertionError(ship.type+" unload="+unload+" tick="+t+
                            " Rust="+carried+"/"+live+"/"+wait+" JAR="+pay.payloads().size+
                            "/"+Groups.unit.size()+"/"+cooldown.getFloat(ai));
                    aboard+=carried;
                    ticks++;
                }
            }
        }
        if(ticks!=1210 || aboard!=605)throw new AssertionError("looping carrier totals");
        System.out.println("OK single stop ticks="+ticks+" loaded="+aboard+" restarts=20");
    }
}
