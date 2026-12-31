import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.blocks.payloads.*;

/** Each path uses the real removal callback. A blocked transfer leaves
 * the wall in the first carrier, even if a second carrier is available. */
public final class CheckCarrierRemoval {
    static void check(Path dir) throws Exception {
        int cases=0,entries=0,kept=0,errors=0;
        var tile=Vars.world.tile(20,20);
        var zero=CheckLogicControl.num(0);
        var enter=new LExecutor.UnitControlI(LUnitControl.payEnter,zero,zero,zero,zero,zero);
        var pickup=new LExecutor.UnitControlI(LUnitControl.payTake,CheckLogicControl.num(1),zero,zero,zero,zero);
        Vars.state.rules.logicUnitControl=true;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("nested-holds.bin"))))){
            while(in.available()>0){
                var type=Vars.content.unit(in.readShort());
                int mode=in.readUnsignedByte();
                boolean blocked=mode%2==1;
                tile.setBlock(Blocks.payloadVoid,Team.sharded,0);
                var b=tile.build;
                if(blocked && mode<6)CheckCargoSensors.load(b,2);
                var u=type.create(Team.sharded);
                var hold=(Payloadc)u;
                var cargo=new BuildPayload(Blocks.copperWall,Team.sharded);
                if(!hold.canPickupPayload(cargo))throw new AssertionError(type);
                hold.addPayload(cargo);
                u.set(160,160);
                u.add();
                Payload target=null;
                Unit carrier=null;
                switch(mode/2){
                    case 0 -> enter.run(CheckLogicControl.executor(u));
                    case 1 -> {
                        if(b.canControlSelect(u) && b.acceptPayload(b,new UnitPayload(u)))
                            Call.unitEnteredPayload(u,b);
                    }
                    case 2 -> {
                        var pilot=Player.create();
                        pilot.team(Team.sharded);
                        pilot.unit(u);
                        if(b.canControlSelect(u))Call.unitBuildingControlSelect(u,b);
                    }
                    case 3 -> {
                        u.elevation=blocked?1:0;
                        carrier=Vars.content.unit(24).create(Team.sharded);
                        carrier.set(160,160);
                        carrier.add();
                        Time.time=1000+100*cases;
                        Vars.state.teams.updateTeamStats();
                        Groups.unit.updatePhysics();
                        pickup.run(CheckLogicControl.executor(carrier));
                        if(((Payloadc)carrier).hasPayload())target=((Payloadc)carrier).payloads().peek();
                    }
                }
                if(mode<6)target=b.getPayload();
                boolean inside=!u.isAdded();
                int remaining=hold.payloads().size;
                if(inside){
                    if(!(target instanceof UnitPayload p) || p.unit!=u)
                        throw new AssertionError("missing passenger "+type+" mode="+mode);
                    entries++;
                }else if(remaining!=1 || hold.payloads().peek()!=cargo)throw new AssertionError(type);
                kept+=remaining;
                boolean rust=in.readBoolean();
                int left=in.readUnsignedByte();
                if((inside!=rust || remaining!=left) && errors++<10)
                    System.err.println(type+" mode="+mode+" Rust="+rust+"/"+left+" JAR="+inside+"/"+remaining);
                b.takePayload();
                if(u.isAdded())u.remove();
                if(carrier!=null)carrier.remove();
                tile.setAir();
                cases++;
            }
        }
        System.out.println("Carrier removal cases="+cases+" admitted="+entries+" kept="+kept);
        if(cases!=64 || entries!=30 || kept!=34 || errors!=0)throw new AssertionError("carrier transitions="+errors);
    }
    public static void main(String[] args)throws Exception{
        CheckAirPower.init();
        Vars.state.rules.unitCap=1000;
        Groups.resize(-250,-250,820,820);
        check(Path.of(args[0]));
    }
}
