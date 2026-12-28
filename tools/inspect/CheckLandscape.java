import arc.Core;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.core.Version;
import mindustry.maps.planet.SerpuloPlanetGenerator;
import mindustry.world.Tile;
import mindustry.world.WorldParams;

/** Inspect the real generator at boundaries between its passes. */
public final class CheckLandscape extends SerpuloPlanetGenerator {
    static final class Done extends RuntimeException {}
    static DataInputStream in;
    static int count, cellsRead, layers;
    static Map<String,Integer> errors = new TreeMap<>();

    void compare(String key, int x, int y, long jar, long rust){
        if(jar!=rust && errors.merge(key,1,Integer::sum)<5){
            System.err.printf("%d %s (%d,%d) JAR %d vs Rust %d%n",sector.id,key,x,y,jar,rust);
        }
    }

    void check(String name){
        try {
            for(int k=0;k<2;k++) compare(name+"-rng",k,0,rand.getState(k),in.readLong());
            for(Tile t:tiles){
                compare(name,t.x,t.y,(t.floorID()<<20)|(t.blockID()<<10)|t.overlayID(),in.readInt());
                cellsRead++;
            }
            layers++;
        } catch(IOException e){throw new UncheckedIOException(e);}
    }

    @Override public void distort(float scale,float magnitude){
        if(magnitude==6)check("rooms");
        super.distort(scale,magnitude);
        if(magnitude==6){
            check("distort");
        }
    }
    @Override public void trimDark(){
        check("ores");
        super.trimDark();
        check("rim");
    }
    @Override public void median(int radius){
        super.median(radius);
        check("median");
    }
    @Override public void inverseFloodFill(Tile start){
        super.inverseFloodFill(start);
        check("caves");
    }
    boolean last;
    @Override public void tech(){
        super.tech();
        check("panels");
        last=true;
    }
    @Override public void pass(arc.func.Intc2 pass){
        super.pass(pass);
        if(last){
            last=false;
            check("decorations");
            throw new Done();
        }
    }

    void run(){
        var planet=Planets.serpulo;
        planet.updateBaseCoverage();
        for(int id:new int[]{1,12,32,93,152,153,218}){
            var part=planet.sectors.get(id);
            Vars.state.rules.sector=part;
            int size=part.getSize();
            try{
                generate(Vars.world.resize(size,size),part,new WorldParams());
                throw new AssertionError("missing observation");
            }catch(Done finished){count++;}
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        Core.files=new arc.mock.MockFiles();
        mindustry.graphics.CacheLayer.init();
        CheckPathfinder.init(8,8);
        try(var data=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"landscape.bin"))))){
            in=data;
            new CheckLandscape().run();
            if(data.read()!=-1)throw new AssertionError("trailing landscape");
        }
        if(!errors.isEmpty())throw new AssertionError(errors);
        System.out.printf("OK landscape build=%s sectors=%d layers=%d tiles=%d%n",Version.buildString(),count,layers,cellsRead);
    }
}
