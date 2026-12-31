import arc.util.Time;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.gen.Groups;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.world.blocks.distribution.Conveyor.ConveyorBuild;

/** Compare both lanes, stack transfers, back pressure and full sync bodies. */
public final class CheckBelts {
    static int tick, block, snapshots;
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static DataInputStream in;
    static void check(String key,float rust,float jar) {
        if (rust!=jar && errors.merge(key,1,Integer::sum)<=3)
            System.err.println(block+" tick="+tick+" "+key+" Rust="+rust+" JAR="+jar);
    }

    static ConveyorBuild belt(int x,int y) {
        var tile=Vars.world.tile(x,y);
        tile.setBlock(Vars.content.block(block),Team.sharded,0);
        return (ConveyorBuild)tile.build;
    }

    static int slots;
    static void run(int order) throws Exception {
        block=in.readShort();
        int[][] xy={{48,48},{49,48},{48,47},{48,49},{47,48}};
        var all=new ConveyorBuild[5];
        int[] sequence=order==2 ? new int[]{2,4,0,1,3} : new int[]{0,1,2,3,4};
        for(int i:sequence)all[i]=belt(xy[i][0],xy[i][1]);
        var a=all[0];
        var b=all[1];
        ConveyorBuild[] sources={all[2],all[3],all[4]};
        a.onProximityUpdate();
        b.onProximityUpdate();
        if (!a.aligned||b.next!=null) throw new AssertionError("invalid belt fixture");
        var reader=belt(60,60);
        // This extra building decodes snapshots only. It must never displace
        // a simulated conveyor when an empty input leaves Groups.build.
        reader.remove();
        if(Groups.build.size()!=5)throw new AssertionError("unexpected group size "+Groups.build.size());
        Time.clear();
        Time.time=240;
        Time.setInternalTime(240);
        for (tick=1;tick<=960;tick++) {
            Time.update();
            int count=0;
            if (tick%7==0 && (tick<201||tick>275)) {
                for (int i=0;i<3;i++) count+=b.removeStack(Vars.content.item(i),1);
            }
            check("withdrawal",in.readInt(),count);
            var item=Vars.content.item(tick/11%3);
            int before=a.len;
            if (tick%89==1) {
                a.handleStack(item,a.acceptStack(item,4,null),null);
            } else if (tick%11==0) {
                var src=sources[tick/11%3];
                if (a.acceptItem(src,item)) a.handleItem(src,item);
            }
            check("accepted",in.readInt(),a.len-before);
            a.enabled=tick<90||tick>105;
            if (tick>=369 && tick<=520) a.applyBoost(1.5f,2f);
            if(order==0){
                a.update();
                b.update();
            }else{
                Groups.build.update();
                for(var t:all){
                    int expected=in.readInt();
                    int actual=Groups.build.rawSeq().indexOf(t,true);
                    if(actual!=expected)throw new AssertionError("instance "+t+" order="+order+
                        " tick="+tick+" expected slot="+expected+" JAR="+actual);
                    slots++;
                }
            }
            for (var t:new ConveyorBuild[]{a,b}) {
                var name=t==a?"input":"output";
                int n=in.readUnsignedByte();
                check(name+" size",n,t.len);
                check(name+" minimum",in.readFloat(),t.minitem);
                for (int j=0;j<n;j++) {
                    check(name+" item",in.readShort(),j<t.len?t.ids[j].id:-1);
                    check(name+" x",in.readFloat(),t.xs[j]);
                    check(name+" y",in.readFloat(),t.ys[j]);
                }
                if (tick==1 || tick%40==0 || tick==97) {
                    byte[] expected=in.readNBytes(in.readInt());
                    var bytes=new ByteArrayOutputStream();
                    t.writeSync(Writes.get(new DataOutputStream(bytes)));
                    if (!Arrays.equals(expected,bytes.toByteArray())) {
                        if (errors.merge("sync",1,Integer::sum)<=3) {
                            var hex=HexFormat.of();
                            System.err.println(block+" tick="+tick+" "+name+" Rust="+hex.formatHex(expected)+" JAR="+hex.formatHex(bytes.toByteArray()));
                        }
                    }
                    for (boolean sync:new boolean[]{true,false}) {
                        var stream=new DataInputStream(new ByteArrayInputStream(expected));
                        Time.delta=0;
                        if (sync) reader.readSync(Reads.get(stream),t.version());
                        else reader.readAll(Reads.get(stream),t.version());
                        Time.delta=1;
                        if (stream.available()!=0 || reader.len!=n) throw new AssertionError("belt reader");
                    }
                    snapshots++;
                }
            }
        }
        for (var x:sources) x.tile.setAir();
        a.tile.setAir();
        b.tile.setAir();
        reader.tile.setAir();
    }

    static void jam() throws Exception {
        block=257;
        var a=belt(48,48);
        var b=belt(49,48);
        a.onProximityUpdate();
        b.onProximityUpdate();
        for(tick=0;tick<=720;tick++) {
            if(tick>0){
                Time.update();
                a.update();
                b.update();
            }
            if(tick%360==0)for(var t:new ConveyorBuild[]{b,a}){
                byte[] raw=in.readNBytes(in.readInt());
                if(tick==0){
                    Time.delta=0;
                    var stream=new DataInputStream(new ByteArrayInputStream(raw));
                    t.readSync(Reads.get(stream),t.version());
                    if(stream.available()!=0)throw new AssertionError("trailing jam data");
                    Time.delta=1;
                }
                check("jam length",3,t.len);
                for(int i=0;i<3;i++)check("jam order",t==a?7-i:10-i,t.ids[i].id);
                var bytes=new ByteArrayOutputStream();
                t.writeSync(Writes.get(new DataOutputStream(bytes)));
                if(!Arrays.equals(bytes.toByteArray(),raw))throw new AssertionError("jam sync at tick "+tick);
                snapshots++;
            }
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Vars.world.resize(128,128).fill();
        String file="belts-"+Version.buildString()+".bin";
        try (var source=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],file))))) {
            in=source;
            for(int order=0;order<3;order++)for(int i=0;i<3;i++)run(order);
            jam();
            if (in.read()!=-1) throw new AssertionError("trailing belt data");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        CheckAirTransport.run(args[0]);
        System.out.println("OK belts build="+Version.buildString()+" ticks=9360 snapshots="+snapshots+" slots="+slots);
    }
}
