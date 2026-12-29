import arc.math.Mathf;
import arc.math.geom.Vec2;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.UnitCommand;
import mindustry.core.GameState;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.payloads.UnitPayload;

/** The live group runs all three turns, including removal and re-addition. */
final class CheckBoarding {
    static int ticks, errors, poses, loaded, printed;
    static boolean failed;
    static String key;
    static void fail(String text){
        errors++;
        if(!failed && printed++<30)System.err.println(key+" "+text);
        failed=true;
    }
    static void pose(DataInputStream in,Unit u,int index)throws IOException{
        float[] state={u.x,u.y,u.vel.x,u.vel.y,u.rotation};
        for(int i=0;i<state.length;i++){
            float f=in.readFloat();
            if(f!=state[i])fail("unit="+index+" field="+i+" Rust="+f+" JAR="+state[i]);
        }
        poses++;
    }
    static void trace(DataInputStream in)throws Exception{
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Groups.init();
        Groups.resize(-250,-250,820,820);
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        var units=new Unit[3];
        var order=new StringBuilder();
        int type=in.readShort();
        for(int i=0;i<3;i++){
            int slot=in.readUnsignedByte();
            order.append(slot);
            var u=Vars.content.unit(slot==0?type:0).create(Team.sharded);
            units[slot]=u;
            u.id=in.readInt();
            u.set(slot==0?80f:slot==1?82f:213f,slot==2?211f:160f);
            u.rotation=slot==0?22f:0f;
            u.vel.x=slot==0?.5f:slot==1?.25f:.75f;
            u.add();
            u.updateLastPosition();
        }
        failed=false;
        var ship=units[0];
        for(int t=1;t<=8;t++){
            Time.delta=1f;
            Time.update();
            Time.time=1000f+t;
            if(t==1 || t==4){
                var ai=ship.command();
                ai.command(t==1?UnitCommand.loadUnitsCommand:UnitCommand.unloadPayloadCommand);
                if(t==1)ai.commandPosition(new Vec2(231f,174f));
                else ai.clearCommands();
            }
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            Mathf.rand.setSeed(911+t);
            Groups.unit.update();
            key=ship.type+" slots="+order+" t="+t;
            int live=in.readUnsignedByte();
            if(live!=Groups.unit.size())throw new AssertionError(key+" active="+live+"/"+Groups.unit.size());
            for(int slot=0;slot<live;slot++){
                int index=in.readUnsignedByte();
                if(Groups.unit.index(slot)!=units[index])fail("unexpected slot "+slot);
                pose(in,units[index],index);
            }
            int count=in.readUnsignedByte();
            var payloads=((Payloadc)ship).payloads();
            if(count!=payloads.size)throw new AssertionError(key+" carried="+count+"/"+payloads.size);
            for(var payload:payloads)pose(in,((UnitPayload)payload).unit,-1);
            ticks++;
            loaded+=count;
        }
    }
    static void run(String dir)throws Exception{
        try(var in=new DataInputStream(Files.newInputStream(Path.of(dir,"boarding-order.bin")))){
            while(in.available()>0)trace(in);
        }
        if(ticks!=240 || poses!=720 || loaded!=90)throw new AssertionError("missing boarding turns");
        System.out.println("Group boarding ticks="+ticks+" poses="+poses+" loaded="+loaded);
        if(errors>0)throw new AssertionError("boarding differences="+errors);
    }
}
