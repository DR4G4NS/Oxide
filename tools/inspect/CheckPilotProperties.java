import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.type.UnitType;
import mindustry.world.blocks.storage.CoreBlock;

/** Check properties against the server executor, then decode both network entities. */
public final class CheckPilotProperties {
    static int cases, ships, teams;
    static void readShip(DataInputStream in,Unit reference,Player pilot)throws Exception{
        if(in.readShort()!=2)throw new AssertionError("entity count");
        var frame=new DataInputStream(new ByteArrayInputStream(in.readNBytes(in.readUnsignedShort())));
        var replica=reference.type.create(Team.sharded);
        replica.id=frame.readInt();
        if(frame.readUnsignedByte()!=replica.classId())throw new AssertionError(reference.type+" class");
        replica.readSync(Reads.get(frame));
        replica.snapSync();
        var observer=Player.create();
        observer.id=frame.readInt();
        if(frame.readUnsignedByte()!=observer.classId())throw new AssertionError("player class");
        observer.readSync(Reads.get(frame));
        observer.snapSync();
        if(frame.available()!=0 || replica.type!=reference.type || replica.team!=reference.team
            || replica.flag!=reference.flag || replica.health!=reference.health || replica.shield!=reference.shield
            || replica.x!=reference.x || replica.y!=reference.y || replica.rotation!=reference.rotation
            || !replica.vel.equals(reference.vel) || replica.stack.amount!=reference.stack.amount
            || replica.stack.item!=reference.stack.item || observer.team()!=pilot.team()
            || observer.x!=reference.x || observer.y!=reference.y)
            throw new AssertionError("sync "+reference.type+" "+replica+" pilot="+observer.team()+" pos="+observer.x+","+observer.y+" flag="+replica.flag);
        ships++;
    }

    static void test(DataInputStream in,UnitType type,boolean core)throws Exception{
        if(in.readShort()!=type.id || in.readBoolean()!=core)throw new AssertionError("type "+type);
        CheckUnitProperties.fresh(type);
        var u=CheckUnitProperties.u;
        u.spawnedByCore=core;
        var player=Player.create();
        player.team(Team.sharded);
        player.unit(u);
        for(Object team:new Object[]{260,Team.get(3),-1,Vars.content.item(0)}){
            if(team instanceof Integer id)CheckUnitProperties.set(LAccess.team,id);
            else{
                CheckUnitProperties.property.setobj(LAccess.team);
                CheckUnitProperties.value.setobj(team);
                CheckUnitProperties.instruction.run(null);
            }
            CheckUnitProperties.same("team",in.readUnsignedByte(),u.team.id);
            CheckUnitProperties.same("pilot",in.readUnsignedByte(),player.team().id);
            teams++;
        }
        CheckUnitProperties.set(LAccess.health,175.25);
        CheckUnitProperties.set(LAccess.shield,50);
        CheckUnitProperties.set(LAccess.x,13.25);
        CheckUnitProperties.set(LAccess.y,16.5);
        CheckUnitProperties.set(LAccess.velocityX,-1.25);
        CheckUnitProperties.set(LAccess.velocityY,2.75);
        CheckUnitProperties.set(LAccess.rotation,254);
        CheckUnitProperties.set(LAccess.flag,-1234.875);
        CheckUnitProperties.set(LAccess.speed,28.5);
        CheckUnitProperties.set(LAccess.armor,3.75);
        for(int id:new int[]{0,1,16}){
            CheckUnitProperties.set(Vars.content.item(id),id==1?-1:0);
            CheckLogicControl.stack(in,u,"empty "+type.name);
            if(core)readShip(in,u,player);
        }
        CheckUnitProperties.set(Vars.content.item(1),33.5);
        for(float value:new float[]{u.health,u.shield,u.x,u.y,u.vel.x,u.vel.y,u.rotation})
            CheckUnitProperties.same("body",in.readFloat(),value);
        CheckUnitProperties.same("flag",in.readDouble(),u.flag);
        CheckUnitProperties.same("count",in.readInt(),u.stack.amount);
        CheckUnitProperties.same("item",in.readShort(),u.stack.item.id);
        CheckUnitProperties.dynamic(in);
        var status=Vars.content.statusEffects().get(1);
        for(double seconds:new double[]{2.5,1.25,0.}){
            CheckUnitProperties.set(status,seconds);
            CheckUnitProperties.same("status",in.readFloat(),u.sense(status));
        }
        if(core)readShip(in,u,player);
        cases++;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"pilot-properties.bin"))))){
            for(int b=339;b<=344;b++)test(in,((CoreBlock)Vars.content.block(b)).unitType,true);
            for(var type:Vars.content.units())if(type.playerControllable)test(in,type,false);
            if(in.read()!=-1)throw new AssertionError("trailing data");
        }
        if(!CheckUnitProperties.errors.isEmpty()){
            CheckUnitProperties.errors.entrySet().stream().limit(10).forEach(System.err::println);
            throw new AssertionError("pilot differences="+CheckUnitProperties.errors.size());
        }
        System.out.println("OK pilot properties build="+Version.buildString()+" cases="+cases+" ships="+ships+" teams="+teams);
    }
}
