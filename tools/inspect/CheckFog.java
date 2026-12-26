import arc.math.Mathf;
import arc.struct.Bits;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.lang.reflect.Method;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.world.*;
import mindustry.world.blocks.defense.Radar.RadarBuild;

/** Compare every map bit with FogControl and round-trip the native save chunk. */
public final class CheckFog {
    static Method circle;
    static int cases,maps,radarTicks,failures;
    static final int width=144,size=width*width;
    static String label;
    static Bits past;
    static void reset(){
        past=new Bits(size);
    }
    static void compare(DataInputStream in,int x,int y,int radius)throws Exception{
        var now=new Bits(size);
        if(radius>0)circle.invoke(null,now,x,y,radius);
        if(radius>=0)circle.invoke(null,past,x,y,radius);
        var dynamic=in.readNBytes(size/8);
        var bytes=in.readNBytes(in.readInt());
        var input=new DataInputStream(new ByteArrayInputStream(bytes));
        Vars.fogControl.read(input);
        if(input.available()!=0)throw new AssertionError("trailing bytes "+input.available());
        for(int i=0;i<size;i++){
            boolean live=(dynamic[i/8]&(1<<(i%8)))!=0;
            boolean discovered=Vars.fogControl.isDiscovered(Team.sharded,i%width,i/width);
            if(live!=now.get(i) || discovered!=past.get(i)){
                if(++failures<12)System.err.printf("%s (%d,%d) r=%d cell=%d,%d live=%s/%s static=%s/%s%n",label,x,y,radius,i%width,i/width,live,now.get(i),discovered,past.get(i));
                break;
            }
        }
        var out=new ByteArrayOutputStream();
        Vars.fogControl.write(new DataOutputStream(out));
        if(!java.util.Arrays.equals(bytes,out.toByteArray()))throw new AssertionError("RLE roundtrip "+label);
        maps++;
    }

    static void checkUnit(DataInputStream in)throws Exception{
        var type=Vars.content.unit(in.readShort());
        label=type.name;
        var unit=type.create(Team.sharded);
        reset();
        for(float[] xy:new float[][]{{32.5f,39.5f},{72,74},{139,13},{7,140}}){
            unit.set(xy[0]*8,xy[1]*8);
            compare(in,unit.tileX(),unit.tileY(),type.fogRadius>0?(int)type.fogRadius:-1);
        }
        cases++;
    }

    static void checkBlock(DataInputStream in,boolean active)throws Exception{
        var block=Vars.content.block(in.readShort());
        int item=in.readShort(),liquid=in.readShort();
        label=block.name+" i="+item+" l="+liquid;
        reset();
        Tile tile=Vars.world.tile(71,72);
        tile.setBlock(block,Team.sharded,0);
        var b=tile.build;
        b.potentialEfficiency=b.efficiency=1;
        if(item>=0){
            var use=Vars.content.item(item);
            for(int i=0;i<32 && b.acceptItem(b,use);i++)b.handleItem(b,use);
        }
        if(liquid>=0)b.liquids.add(Vars.content.liquid(liquid),10f);
        if(active){
            var field=mindustry.world.blocks.defense.turrets.ContinuousLiquidTurret.ContinuousLiquidTurretBuild.class.getDeclaredField("activated");
            field.setAccessible(true);
            field.setBoolean(b,true);
        }
        compare(in,tile.x,tile.y,Mathf.round(b.fogRadius()));
        tile.setAir();
        cases++;
    }

    static void radar(DataInputStream in)throws Exception{
        var t=Vars.world.tile(75,72);
        t.setBlock(Blocks.radar,Team.sharded,0);
        var b=(RadarBuild)t.build;
        Time.delta=1;
        for(int tick=1;tick<=1200;tick++){
            b.efficiency=(tick<=120||tick>=623&&tick<=691)?0:(tick<=200||tick>=760&&tick<=831)?.5f:1;
            b.updateTile();
            float progress=in.readFloat(),smooth=in.readFloat(),announced=in.readFloat();
            if(b.progress!=progress||b.smoothEfficiency!=smooth||b.lastRadius!=announced)
                throw new AssertionError("radar at "+tick+" JAR="+b.progress+"/"+b.smoothEfficiency+"/"+b.lastRadius+" Rust="+progress+"/"+smooth+"/"+announced);
            radarTicks++;
        }
    }
    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        Vars.state.set(GameState.State.playing);
        Vars.state.rules.fog=Vars.state.rules.staticFog=true;
        Vars.state.rules.waves=false;
        Vars.fogControl.read(new DataInputStream(new ByteArrayInputStream(new byte[]{0,0,(byte)width,0,(byte)width})));
        circle=FogControl.class.getDeclaredMethod("circle",Bits.class,int.class,int.class,int.class);
        circle.setAccessible(true);
        for(int y=0;y<width;y++)for(int x=0;x<width;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"fog.bin"))))){
            while(in.available()>0){
                switch(in.readUnsignedByte()){
                    case 0->checkUnit(in);
                    case 1->checkBlock(in,false);
                    case 3->checkBlock(in,true);
                    case 2->radar(in);
                    default->throw new AssertionError("invalid case");
                }
            }
        }
        if(failures>0)throw new AssertionError("incorrect masks "+failures);
        System.out.println("OK fog build="+Version.buildString()+" cases="+cases+" maps="+maps+" cells="+(maps*size)+" radar="+radarTicks);
    }
}
