import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.*;

/** Ask both generated handlers about the same two building origins.
 * Observe inventory after delivery separately from the arguments sent
 * to the actor, the action filter and a second connected player. */
public final class CheckItemActions {
    static String step;
    static int cases,filters,recipients,deliveries,forwards,op,origin;
    static int filterItem,filterAmount;
    static final CheckForwarding.Peer actor=new CheckForwarding.Peer(1);
    static Net network;

    static void eq(String field,int rust,int jar) {
        if(rust!=jar)throw new AssertionError(step+" "+field+" Rust="+rust+" JAR="+jar);
    }

    static void compare(DataInputStream in)throws IOException {
        int frames=in.readUnsignedByte();
        var actual=CheckForwarding.actual;
        eq("packets "+actual.keySet(),frames,actual.size());
        for(int i=0;i<frames;i++){
            boolean reliable=in.readBoolean();
            byte[] data=CheckBuildingActions.blob(in);
            int id=data[0]&255;
            var got=actual.remove(id);
            if(got==null||got.mask!=3||got.reliable!=reliable||!Arrays.equals(data,got.data))
                throw new AssertionError(step+" packet "+id+" Rust="+HexFormat.of().formatHex(data)+
                    " JAR="+(got==null?"absent":HexFormat.of().formatHex(got.data)+
                    " reliable="+got.reliable+" mask="+got.mask));
            if(id==99||id==150)forwards++;
            else deliveries++;
            recipients+=2;
        }
    }

    static void layout(DataInputStream in)throws Exception {
        Vars.world.setGenerating(true);
        Groups.clear();
        CheckShipping.init();
        Vars.world.setGenerating(false);
        Vars.state.rules.unitCap=1000;
        var counters=new CheckCampaign.Deltas(CheckShipping.live);
        var block=Vars.content.block(in.readShort());
        Team owner=Team.get(in.readUnsignedByte());
        var core=CheckCoreStorage.put(16,18,block,owner);
        var linked=CheckCoreStorage.put(16+block.size/2+1,18,Blocks.container,owner);
        step=block.name+" team="+owner;
        eq("capacity",in.readInt(),owner.core().storageCapacity);
        for(var target:new Building[]{core,linked}){
            origin=target.pos();
            for(int sample=0;sample<22*20;sample++){
                Time.clear();
                int requested=in.readInt();
                op=in.readUnsignedByte();
                var item=Vars.content.item(in.readShort());
                var stock=in.readInt();
                var team=Team.get(in.readUnsignedByte());
                float x=in.readFloat(),y=in.readFloat();
                int held=in.readShort(), count=in.readInt();
                step=block.name+" owner="+owner+" target="+target.block+" item="+item+" op="+op;
                if(Vars.world.build(requested)!=target)throw new AssertionError(step+" missing footprint");
                Vars.state.rules.editor=op==7||op==17;
                Vars.state.rules.coreIncinerates=op==2;
                Vars.state.rules.onlyDepositCore=op==4;
                core.items.set(item,stock);
                var p=actor.player=Player.create();
                actor.uuid="inventory-"+cases/10;
                p.id=17;
                p.name="test";
                p.con=actor;
                p.team(team);
                var unit=UnitTypes.alpha.create(team);
                unit.id=2500017;
                unit.set(x,y);
                if(held>=0)unit.addItem(Vars.content.item(held),count);
                if(op!=8&&op!=18)unit.add();
                p.unit(unit);
                p.set(x,y);
                var bytes=new ByteArrayOutputStream();
                var out=new DataOutputStream(bytes);
                out.writeInt(requested);
                if(op>=10){
                    out.writeShort(item.id);
                    out.writeInt(41);
                }
                Packet packet=Net.newPacket((byte)(op<10?150:99));
                var payload=new DataInputStream(new ByteArrayInputStream(bytes.toByteArray()));
                packet.read(new Reads(payload),bytes.size());
                CheckForwarding.actual.clear();
                filterItem=-1;
                Net previous=Vars.net;
                try {
                    Vars.net=network;
                    network.handleServerReceived(actor,packet);
                } finally {
                    Vars.net=previous;
                }
                if(payload.read()!=-1)throw new AssertionError(step+" unread payload");
                if(in.readBoolean()){
                    eq("action item",in.readShort(),filterItem);
                    eq("action amount",in.readInt(),filterAmount);
                } else eq("unexpected action",-1,filterItem);
                compare(in);
                eq("carried",in.readInt(),unit.stack.amount);
                eq("type",in.readShort(),unit.item().id);
                eq("stock",in.readInt(),core.items.get(item));
                eq("core delta",in.readInt(),counters.core(item));
                eq("production",in.readInt(),counters.produced(item));
                if(unit.isAdded())unit.remove();
                cases++;
            }
        }
    }

    public static void main(String[] args)throws Exception {
        var dir=Path.of(args[0]);
        CheckRoundState.init(dir);
        network=CheckForwarding.server(List.of(actor,new CheckForwarding.Peer(2)));
        CheckDepositRate.verify(dir);
        Vars.netServer.admins.addActionFilter(a->{
            if(filterItem!=-1||a.tile.pos()!=origin||a.type!=(op<10?
                Administration.ActionType.depositItem:Administration.ActionType.withdrawItem))
                throw new AssertionError(step+" invalid filter context");
            filterItem=a.item.id;
            filterAmount=a.itemAmount;
            filters++;
            return op!=19;
        });
        try(var input=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("transfers.bin"))))){
            for(int i=0;i<12;i++)layout(input);
            if(input.read()!=-1)throw new AssertionError("trailing transfers");
        }
        System.out.println("OK inventory actions build="+Version.buildString()+" cases="+cases+
            " filters="+filters+" deliveries="+deliveries+" forwards="+forwards+" recipients="+recipients);
    }
}
