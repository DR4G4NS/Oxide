import arc.Core;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.net.Net;
import mindustry.world.blocks.payloads.*;
import mindustry.world.blocks.payloads.PayloadBlock.PayloadBlockBuild;
import mindustry.world.blocks.payloads.PayloadConveyor.PayloadConveyorBuild;
import mindustry.world.blocks.payloads.PayloadRouter.PayloadRouterBuild;

/** Run a bound UnitControlI and compare the select RPC and the receiving slot. */
public final class CheckLogicEntry {
    static class Capture extends Net {
        byte[] event;
        Capture(){ super(null); }
        public boolean active(){ return true; }
        public boolean server(){ return true; }
        public boolean client(){ return false; }
        public void send(Object packet, boolean reliable){
            if (!(packet instanceof UnitBuildingControlSelectCallPacket select) || !reliable || event!=null)
                throw new AssertionError(packet);
            var buffer=new ByteArrayOutputStream();
            buffer.write(Net.getPacketId(select));
            select.write(Writes.get(new DataOutputStream(buffer)));
            event=buffer.toByteArray();
        }
    }

    static int errors;
    static void compare(String context,String field,boolean ok){
        if(!ok && errors++<15)System.err.println(context+" "+field);
    }

    static void check(Path dir) throws Exception{
        var original=Vars.net;
        var events=new Capture();
        var app=Core.app;
        var pending=new ArrayList<Runnable>();
        Core.app=new arc.mock.MockApplication(){
            public void post(Runnable r){ pending.add(r); }
        };
        Vars.state.rules.logicUnitControl=true;
        int tries=0,entered=0,selected=0,offsets=0;
        int prior=errors;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("logic-entry.bin"))))){
            var zero=CheckLogicControl.num(0);
            var instruction=new LExecutor.UnitControlI(LUnitControl.payEnter,zero,zero,zero,zero,zero);
            var tile=Vars.world.tile(20,20);
            while(in.available()>0){
                var block=Vars.content.block(in.readShort());
                var type=Vars.content.unit(in.readShort());
                int scenario=in.readUnsignedByte();
                float x=in.readFloat(),y=in.readFloat();
                int id=in.readInt();
                boolean inside=in.readBoolean();
                byte[] packet=null;
                int n=in.readUnsignedByte();
                if(n>1)throw new AssertionError(n);
                if(n==1)packet=in.readNBytes(in.readUnsignedByte());
                float dx=in.readFloat(),dy=in.readFloat(),angle=in.readFloat();
                int direction=in.readInt();
                tile.setBlock(block,Team.sharded,3);
                var b=tile.build;
                var u=type.create(scenario==7?Team.crux:Team.sharded);
                u.id=id;
                u.spawnedByCore=scenario==8;
                u.set(x,y);
                u.rotation=27;
                u.add();
                var exec=CheckLogicControl.executor(u);
                exec.privileged=true;
                events.event=null;
                Vars.net=events;
                instruction.run(exec);
                Vars.net=original;
                for(var r : pending)r.run();
                pending.clear();
                String context=block+" "+type+" #"+scenario+" "+x+","+y;
                boolean admitted=!u.isAdded();
                compare(context,"entered="+admitted,inside==admitted);
                compare(context,"packet "+Arrays.toString(packet)+" vs "+Arrays.toString(events.event),Arrays.equals(packet,events.event));
                if(events.event!=null)selected++;
                if(admitted){
                    entered++;
                    if(!(b.getPayload() instanceof UnitPayload p && p.unit==u))throw new AssertionError(context);
                    if(b instanceof PayloadBlockBuild<?> pb){
                        compare(context,"motion "+pb.payVector,dx==pb.payVector.x && dy==pb.payVector.y && angle==pb.payRotation);
                        if(!pb.payVector.isZero())offsets++;
                    }else if(b instanceof PayloadConveyorBuild lane){
                        compare(context,"lane",angle==lane.itemRotation);
                        if(b instanceof PayloadRouterBuild router)compare(context,"dir",direction==router.recDir+1);
                    }
                    var next=type.create(u.team);
                    next.set(x,y);
                    next.add();
                    events.event=null;
                    Vars.net=events;
                    instruction.run(CheckLogicControl.executor(next));
                    Vars.net=original;
                    if(!next.isAdded() || events.event!=null || b.getPayload()!=p)
                        throw new AssertionError(context+" occupied");
                    next.remove();
                    b.takePayload();
                }else u.remove();
                tile.setAir();
                tries++;
            }
        }finally{Vars.net=original;Core.app=app;}
        System.out.println("Logic entry attempts="+tries+" entered="+entered+" packets="+selected+" offsets="+offsets);
        if(tries!=4860 || entered!=690 || selected!=690 || offsets!=328)
            throw new AssertionError("incomplete selection matrix");
        if(errors!=prior)throw new AssertionError("Logic entry differences="+(errors-prior));
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Vars.state.rules.unitCap=1000;
        Groups.resize(-250,-250,820,820);
        check(Path.of(args[0]));
    }
}
