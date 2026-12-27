import arc.Core;
import arc.struct.Seq;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.StatusEffects;
import mindustry.core.Version;
import mindustry.game.*;
import mindustry.io.JsonIO;

/** Compare initialized Waves and operator-defined SpawnGroups to the
 * authoritative deployment list, before and after a Rules round trip. */
public final class CheckSpawnGroups {
    static int cases,groups,waves,entries;
    static long units;
    static String label;
    static String string(DataInputStream in)throws IOException{
        if(!in.readBoolean())throw new IOException("missing string");
        return in.readUTF();
    }
    static void check(boolean ok,String name){
        if(!ok)throw new AssertionError(label+" "+name);
    }
    static int effect(SpawnGroup g){
        return g.effect==null||g.effect==StatusEffects.none?-1:g.effect.id;
    }
    static int payloads(SpawnGroup g){
        return g.payloads==null?0:g.payloads.size;
    }
    static void group(DataInputStream in,SpawnGroup g,int wave,int count)throws IOException{
        check(in.readShort()==g.type.id,"type "+g.type);
        check(in.readInt()==count,"amount "+count);
        check(in.readFloat()==g.getShield(wave),"shield "+g.getShield(wave));
        check(in.readShort()==effect(g),"status "+g.effect);
        check(in.readInt()==g.spawn,"spawn");
        check(in.readShort()==(g.team==null?-1:g.team.id),"team");
        check(in.readShort()==(g.items==null?-1:g.items.item.id),"item");
        check(in.readInt()==(g.items==null?0:g.items.amount),"stack");
        check(in.readShort()==payloads(g),"payload count");
        for(int i=0;i<payloads(g);i++)check(in.readShort()==g.payloads.get(i).id,"payload");
        units+=count;
        entries++;
    }
    static void test(DataInputStream in)throws IOException {
        String input=string(in);
        Seq<SpawnGroup> original=input.equals("null")?new Waves().get():JsonIO.read(Rules.class,"{spawns:"+input+"}").spawns;
        Seq<SpawnGroup> live=JsonIO.read(Rules.class,string(in)).spawns;
        label="case="+(++cases);
        check(original.size==in.readShort()&&live.size==original.size,"groups "+original.size+"/"+live.size);
        groups+=original.size;
        for(int index=0;index<726;index++){
            int wave=index<720?index:new int[]{999,2147,2148,100000,1000000,Integer.MAX_VALUE}[index-720];
            int active=in.readUnsignedShort();
            for(int n=0;n<original.size;n++){
                var g=original.get(n);
                var joined=live.get(n);
                label="case="+cases+" wave="+wave+" index="+n+" "+g.type;
                int count=g.getSpawned(wave);
                check(count==joined.getSpawned(wave)&&g.getShield(wave)==joined.getShield(wave),"amount or shield after rejoin");
                if(index==0){
                    check(g.type==joined.type&&g.team==joined.team&&g.spawn==joined.spawn&&effect(g)==effect(joined),"group after rejoin");
                    check(payloads(g)==payloads(joined),"payload count after rejoin");
                    for(int p=0;p<payloads(g);p++)check(g.payloads.get(p)==joined.payloads.get(p),"payload after rejoin");
                    check(g.items==null?joined.items==null:g.items.equals(joined.items),"items after rejoin");
                }
                if(count<=0)continue;
                group(in,g,wave,count);
                active--;
            }
            check(active==0,"extra fields "+active);
            waves++;
        }
    }
    public static void main(String[] args)throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Core.files=new arc.mock.MockFiles();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"spawns.bin"))))){
            for(int i=0;i<8;i++)test(in);
            if(in.read()!=-1)throw new IOException("extra spawn data");
        }
        System.out.println("OK spawns build="+Version.buildString()+" cases="+cases+" groups="+groups+
            " waves="+waves+" entries="+entries+" units="+units);
    }
}
