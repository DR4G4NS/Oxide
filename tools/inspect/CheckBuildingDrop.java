import java.io.*;
import arc.util.io.Writes;
import mindustry.net.Net;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.*;
import mindustry.world.blocks.payloads.BuildPayload;

/** Compare live player and processor drops with Payloadc.canDropPayload,
 * including the carrier's own collision box, editor limits and water. */
public final class CheckBuildingDrop {
    static int tested,accepted,blocked;
    static class Server extends Net{
        Server(){super(null);}
        public boolean active(){return true;}
        public boolean server(){return true;}
        public boolean client(){return false;}
        public void send(Object packet, boolean reliable){
            if(!(packet instanceof PayloadDroppedCallPacket p) || !reliable || message!=null)
                throw new AssertionError("unexpected packet "+packet);
            message=body(p);
        }
    }
    static byte[] message;
    static byte[] body(PayloadDroppedCallPacket p){
        var out=new ByteArrayOutputStream();
        out.write(Net.getPacketId(p));
        p.write(Writes.get(new DataOutputStream(out)));
        return out.toByteArray();
    }
    static final Map<String,Integer> failures=new LinkedHashMap<>();
    static void add(Unit u){
        Groups.unit.add(u);
        Groups.unit.tree().insert(u);
    }
    static void layout(int mode,int rotation,DataInputStream input)throws Exception{
        var team=Team.sharded;
        var r=Vars.state.rules;
        r.waves=false;
        r.enemyCoreBuildRadius=0;
        r.editor=mode==4;
        int ground=mode==6?21:33;
        for(int y=0;y<144;y++)for(int x=0;x<144;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,ground,0,0));
        if(mode==7)Vars.world.tile(40,40).setBlock(Blocks.copperWall,team,0);
        Groups.unit.clear();
        Groups.unit.tree().clear();
        var oct=Vars.content.unit(24).create(team);
        oct.id=10;
        oct.set(320,320);
        oct.elevation=mode==8?0:1;
        var carrier=(Payloadc)oct;
        add(oct);
        if(mode==1 || mode==2 || mode==9){
            var other=Vars.content.unit(mode==2?11:0).create(mode==1?Team.crux:team);
            other.set(mode==9?328:320,320);
            other.elevation=0;
            add(other);
        }
        for(var block:Vars.content.blocks()){
            if(!block.hasBuilding()||block.buildVisibility==mindustry.world.meta.BuildVisibility.hidden)continue;
            var payload=new BuildPayload(block,team);
            if(!payload.build.canPickup())continue;
            if(input.readShort()!=block.id)throw new AssertionError("order "+block);
            payload.build.rotation=rotation;
            carrier.payloads().clear();
            carrier.addPayload(payload);
            r.bannedBlocks.clear();
            if(mode==5)r.bannedBlocks.add(block);
            r.blockLimits.clear();
            var builds=team.data().getBuildings(block);
            builds.clear();
            if(mode==3||mode==4){
                builds.add(block.newBuilding().create(block,team));
                r.blockLimits.put(block,1);
            }
            boolean expected=carrier.canDropPayload();
            if(expected!=input.readBoolean()){
                String error=block+" mode="+mode+" JAR="+expected;
                if(failures.size()<20 && !failures.containsKey(error))System.err.println(error+" rotation="+rotation);
                failures.merge(error,1,Integer::sum);
            }
            var rust=input.readNBytes(input.readInt());
            if(!expected){
                message=null;
                Call.payloadDropped(oct,320,320);
                if(!carrier.hasPayload() || carrier.payloads().peek()!=payload)throw new AssertionError("cargo lost "+block);
                if(!Arrays.equals(rust,message))throw new AssertionError("blocked "+block+" Rust="+Arrays.toString(rust)+" JAR="+Arrays.toString(message));
                blocked++;
            }else{
                var p=new PayloadDroppedCallPacket();
                p.unit=oct;p.x=p.y=320;
                if(!Arrays.equals(rust,body(p)))throw new AssertionError("accepted packet "+block);
            }
            tested++;
            if(expected)accepted++;
        }
    }
    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        Vars.net=new Server();
        try(var input=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"landing.bin"))))){
            for(int mode=0;mode<10;mode++)for(int rotation=0;rotation<4;rotation++)layout(mode,rotation,input);
            if(input.read()!=-1)throw new AssertionError("trailing payloads");
        }
        if(!failures.isEmpty())throw new AssertionError(failures.size()+" divergent landings, accepted="+accepted);
        System.out.println("OK landing build="+Version.buildString()+" tests="+tested+" accepted="+accepted+" blocked="+blocked);
    }
}
