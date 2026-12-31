import arc.Events;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.Tile;
import mindustry.world.blocks.campaign.LandingPad.LandingPadBuild;
import mindustry.world.blocks.payloads.Payload;

/** Follow a landing operation from the ground, through an Oct's hold,
 * and back to the ground. All campaign rates are sampled by SectorInfo. */
public final class CheckPadFlight {
    static final Map<String,Integer> errors = new TreeMap<>();
    static final List<Integer> notices = new ArrayList<>();
    static int tick,mode,lift;
    static boolean rival;
    static int cases,updates,held,ground,blocks,calls,empty,touchdowns,flying;

    static void mismatch(String field,String values) {
        var key=field+"/"+mode;
        if(errors.putIfAbsent(key,0)==null)
            System.err.println("first "+key+" lift="+lift+" rival="+rival+" t="+tick+" "+values);
        errors.merge(key,1,Integer::sum);
    }

    static void value(DataInputStream in,String key,float actual)throws IOException{
        float rust=in.readFloat();
        if(rust!=actual)mismatch(key,"Rust="+rust+" JAR="+actual);
    }

    static void compare(DataInputStream in, LandingPadBuild pad, Payload payload)throws IOException {
        var buf=new ByteArrayOutputStream();
        var writer=new Writes(new DataOutputStream(buf));
        if(payload!=null){
            Payload.write(payload,writer);
            held++;
        }else{
            pad.writeSync(writer);
            ground++;
            if(tick%120==0)blocks++;
        }
        byte[] a=in.readNBytes(in.readInt()), b=buf.toByteArray();
        if(!Arrays.equals(a,b)) {
            var fmt=HexFormat.of();
            mismatch(payload!=null?"payload":"ground","at="+Arrays.mismatch(a,b)+" Rust="+fmt.formatHex(a)+" JAR="+fmt.formatHex(b));
        }
    }

    static void trial(DataInputStream in)throws Exception {
        mode=in.readUnsignedByte();
        lift=in.readInt();
        rival=in.readBoolean();
        boolean sandbox=in.readBoolean();
        Events.fire(new EventType.ResetEvent());
        CheckShipping.init();
        var target=CheckShipping.live;
        if(sandbox){
            Vars.state.rules.sector=null;
            Vars.state.rules.infiniteResources=true;
        }
        var source=CheckShipping.west;
        source.info.destination=target;
        var rate=new SectorInfo.ExportStat();
        rate.mean=1;
        source.info.export.put(Items.copper,rate);
        target.info.importCooldownTimers.put(Items.copper,1f);
        var pad=CheckLandingQueue.place(14<<16|14,0,-4);
        var peer=rival?CheckLandingQueue.place(10<<16|28,0,107):null;
        var oct=UnitTypes.oct.create(Team.sharded);
        oct.set(pad.x,pad.y);
        var hold=(Payloadc)oct;
        for(tick=1;tick<=806;tick++){
            notices.clear();
            CheckShipping.step();
            Vars.state.rules.unitPayloadUpdate=mode==1 || mode==2 && tick>=178;
            if(tick==lift){
                if(!hold.canPickup(pad))throw new AssertionError("pickup");
                hold.pickup(pad);
                oct.set(212,196);
            }
            if(tick==405){
                if(!hold.dropLastPayload()||Vars.world.tile(26,24).build!=pad)throw new AssertionError("drop");
            }
            var payload=tick>=lift && tick<405?hold.payloads().first():null;
            boolean descending=pad.arriving!=null;
            if(payload!=null)payload.update(oct,null);
            if(peer!=null && tick>=405)peer.update();
            if(payload==null)pad.update();
            if(peer!=null && tick<405)peer.update();
            if(descending && pad.arriving==null){
                touchdowns++;
                if(payload!=null)flying++;
            }
            int n=in.readInt();
            var rust=new ArrayList<Integer>();
            for(int i=0;i<n;i++)rust.add(in.readInt());
            if(!rust.equals(notices))mismatch("RPC","Rust="+rust+" JAR="+notices);
            if(!sandbox){
                var info=target.info;
                value(in,"timer",info.importCooldownTimers.get(Items.copper,0f));
                for(var table:List.of(info.production,info.rawProduction,info.export,info.imports)){
                    var stat=table.get(Items.copper);
                    value(in,"flow",stat==null?0f:stat.mean);
                }
            }
            compare(in,pad,payload);
            if(peer!=null)compare(in,peer,null);
            updates++;
        }
        cases++;
    }

    public static void main(String[] args)throws Exception {
        var dir=Path.of(args[0]);
        CheckRoundState.init(dir);
        arc.Core.settings.setJson(mindustry.io.JsonIO.json);
        Vars.emptyTile=new Tile(32747,32747);
        Vars.net=new Net(null){
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public void send(Object message,boolean reliable){
                if(message instanceof LandingPadLandedCallPacket p){
                    notices.add(p.tile.pos());
                    calls++;
                    if(p.tile==Vars.emptyTile)empty++;
                }
            }
        };
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("pad-flight.bin"))))){
            for(int i=0;i<48;i++)trial(in);
            if(in.read()!=-1)throw new AssertionError("trailing flight data");
        }
        String report="pad flight build="+Version.buildString()+" cases="+cases+" ticks="+updates+" payloads="+held+
            " floor="+ground+" snapshots="+blocks+" calls="+calls+" empty="+empty+" touchdowns="+touchdowns+" flying="+flying;
        if(!errors.isEmpty())throw new AssertionError(report+" "+errors);
        System.out.println("OK "+report);
    }
}
