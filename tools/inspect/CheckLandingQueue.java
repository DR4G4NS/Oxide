import arc.Events;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.game.EventType.ResetEvent;
import mindustry.game.SectorInfo;
import mindustry.gen.LandingPadLandedCallPacket;
import mindustry.net.Net;
import mindustry.world.blocks.campaign.LandingPad.LandingPadBuild;

/** A pad can disappear between the reservation and its callback. Drive the
 * real queue, including the priority exchange and the tile-based RPC. */
public final class CheckLandingQueue {
    static final Map<String,Integer> errors = new TreeMap<>();
    static int cases,tick,calls,updates,bodies,snapshots,missing,replaced,lead;
    static int outcome,change,slot;

    static void mismatch(String key,String reason){
        if(errors.putIfAbsent(key,0)==null)
            System.err.println("first "+key+" case="+cases+" slot="+slot+" edit="+change+" tick="+tick+" "+reason);
        errors.merge(key,1,Integer::sum);
    }

    static void compare(String key,float rust,float jar){
        if(rust!=jar)mismatch(key,"Rust="+rust+" JAR="+jar);
    }

    static LandingPadBuild place(int pos,int item,int rank){
        var pad=(LandingPadBuild)CheckPads.place(pos,428);
        pad.priority=rank;
        pad.config=item<0?null:Vars.content.item(item);
        pad.liquids.add(Liquids.water,3000);
        return pad;
    }

    static void edit(List<LandingPadBuild> order,LandingPadBuild[] pads){
        var old=pads[slot];
        int pos=old.pos();
        switch(change){
            case 0 -> {}
            case 1 -> old.config=null;
            case 2 -> old.config=Items.lead;
            case 3,4,5,6,7 -> {
                pads[slot]=null;
                order.remove(old);
                if(change==3)old.tile.remove();
                else if(change==4)CheckPads.place(pos,266);
                else {
                    old.tile.remove();
                    var fresh=place(pos,change-6,-300);
                    order.add(fresh);
                    pads[slot]=fresh;
                }
            }
            case 8 -> old.enabled=false;
            case 9 -> old.liquids.clear();
            case 10,11,12,13 -> {
                if(change==10)old.config=null;
                if(change==11)old.config=Items.lead;
                order.remove(old);
                old.tile.remove();
                pads[slot]=null;
                if(change!=10){
                    int site=change==11?pos:pos+1;
                    var fresh=place(site,change==13?1:0,-300);
                    order.add(fresh);
                    pads[slot]=fresh;
                }
            }
            default -> throw new AssertionError("unknown edit "+change);
        }
    }

    static void trial(DataInputStream in) throws IOException {
        var pads=new LandingPadBuild[3];
        for(int i=0;i<3;i++)pads[i]=place(in.readInt(),0,in.readInt());
        var order=new ArrayList<>(List.of(pads));
        slot=in.readUnsignedByte();
        change=in.readUnsignedByte();
        var live=CheckShipping.live;
        var source=CheckShipping.west;
        source.info.destination=live;
        var rate=new SectorInfo.ExportStat();
        rate.mean=1;
        source.info.export.put(Items.copper,rate);
        live.info.importCooldownTimers.put(Items.copper,1f);
        for(tick=1;tick<=401;tick++){
            CheckShipping.step();
            if(tick==2)edit(order,pads);
            outcome=-1;
            for(var pad:order)pad.update();
            updates++;
            compare("RPC",in.readInt(),outcome);
            for(var item:List.of(Items.copper,Items.lead))
                compare("timer",in.readFloat(),live.info.importCooldownTimers.get(item,0f));
            for(var pad:pads){
                if(in.readBoolean()!=(pad!=null))throw new AssertionError("pad presence case "+cases);
                if(pad==null)continue;
                try{CheckDucts.check(in,pad,tick);}
                catch(AssertionError e){mismatch("body",e.getMessage());}
                bodies++;
                if(tick%120==0)snapshots++;
            }
        }
    }

    public static void main(String[] args) throws Exception {
        var dir=Path.of(args[0]);
        CheckRoundState.init(dir);
        arc.Core.settings.setJson(mindustry.io.JsonIO.json);
        Vars.net=new Net(null){
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public void send(Object message,boolean reliable){
                if(message instanceof LandingPadLandedCallPacket p){
                    if(outcome!=-1||!reliable)throw new AssertionError("landing delivery");
                    outcome=p.tile.pos();
                    calls++;
                    if(p.tile.build instanceof LandingPadBuild receiver){
                        if(receiver.priority==-300)replaced++;
                        if(receiver.arriving==Items.lead)lead++;
                    }else missing++;
                }
            }
        };
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("landing-queue.bin"))))){
            CheckShipping.legacy=false;
            for(int i=0;i<80;i++){
                cases++;
                Events.fire(new ResetEvent());
                CheckShipping.init();
                trial(in);
            }
            if(in.read()!=-1)throw new AssertionError("extra landing data");
        }
        String report="landing queue build="+Version.buildString()+" cases="+cases+" ticks="+updates+" calls="+calls+
            " empty="+missing+" replaced="+replaced+" lead="+lead+" bodies="+bodies+" snapshots="+snapshots;
        if(!errors.isEmpty())throw new AssertionError(report+" "+errors);
        System.out.println("OK "+report);
    }
}
