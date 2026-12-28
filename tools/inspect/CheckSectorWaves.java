import arc.Core;
import arc.math.Rand;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import mindustry.content.Planets;
import mindustry.core.Version;
import mindustry.game.*;
import mindustry.io.JsonIO;

/** Verify the exact Groups, including JSON defaults, and their live wave totals. */
public final class CheckSectorWaves {
    static int cases, groups, waves;
    static boolean same(SpawnGroup a,SpawnGroup b){
        return a.type==b.type && a.begin==b.begin && a.end==b.end && a.spacing==b.spacing &&
            a.max==b.max && a.unitScaling==b.unitScaling && a.shields==b.shields &&
            a.shieldScaling==b.shieldScaling && a.unitAmount==b.unitAmount && a.spawn==b.spawn &&
            a.effect==b.effect && a.items==b.items && a.payloads==b.payloads && a.team==b.team;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        Core.files=new arc.mock.MockFiles();
        mindustry.graphics.CacheLayer.init();
        CheckPathfinder.init(8,8);
        Planets.serpulo.updateBaseCoverage();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"bands.bin"))))){
            for(var s:Planets.serpulo.sectors){
                if(s.preset!=null)continue;
                for(int mode=0;mode<6;mode++){
                    var expected=Waves.generate(s.threat,new Rand(s.id),mode>=2,mode>=4,(mode&1)==1);
                    String json=new String(in.readNBytes(in.readInt()),StandardCharsets.UTF_8);
                    var got=JsonIO.read(Rules.class,json).spawns;
                    // SpawnGroup.read gives omitted effects the actual status "none".
                    // Round-trip both sets of rules through the client's own reader.
                    var sent=new Rules();
                    sent.spawns=expected;
                    var received=JsonIO.read(Rules.class,JsonIO.write(sent)).spawns;
                    String where="sector "+s.id+" mode "+mode;
                    if(expected.size!=got.size)throw new AssertionError(where+" groups "+expected.size+" / "+got.size);
                    for(int i=0;i<got.size;i++){
                        if(!same(received.get(i),got.get(i)))throw new AssertionError(where+" group "+i+" JAR "+received.get(i)+" Rust "+got.get(i));
                        groups++;
                    }
                    for(int w:new int[]{0,1,2,6,9,18,30,60,99,127,150,151,178,240,499}){
                        int count=0;
                        float shield=0;
                        for(var g:expected){
                            int n=g.getSpawned(w);
                            count+=n;
                            shield+=n*g.getShield(w);
                        }
                        if(in.readInt()!=count || in.readFloat()!=shield)throw new AssertionError(where+" wave "+w);
                        waves++;
                    }
                    cases++;
                }
            }
            if(in.read()!=-1)throw new AssertionError("extra bands");
        }
        System.out.printf("OK sector waves build=%s cases=%d bands=%d waves=%d%n",Version.buildString(),cases,groups,waves);
    }
}
