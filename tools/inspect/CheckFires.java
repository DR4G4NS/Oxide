import arc.Events;
import arc.math.Mathf;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.entities.Fires;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.meta.*;

/** Compare the fire clock, ignition, propagation, building damage and
 * emitted bullets while advancing only the Fire entities. */
public final class CheckFires {
    static final int oxygen=Env.oxygen;
    static int bodies;

    static Tile init(int mode) {
        Groups.clear();
        Vars.world.resize(32,32).fill();
        for(int y=0;y<32;++y) for(int x=0;x<32;++x)
            Vars.world.tiles.set(x,y,new Tile(x,y,mode==1 && x==16 && y==16 ? 22 : 33,0,0));
        Vars.emptyTile=Vars.world.tile(0,0);
        Events.fire(new EventType.WorldLoadEvent());
        Vars.state.envAttrs.clear();
        Vars.state.rules.fire=mode!=6;
        if(mode==7) Vars.state.rules.env&=~oxygen;
        if(mode==5) Vars.state.envAttrs.add(Weathers.rain.attrs);
        Tile t=Vars.world.tile(16,16);
        if(mode==2 || mode>=6) t.setBlock(Blocks.copperWall,Team.crux);
        if(mode==3) {
            t.setBlock(Blocks.container,Team.crux);
            t.build.items.add(Items.pyratite,300);
        }
        if(mode==4) {
            t.setBlock(Blocks.liquidContainer,Team.crux);
            t.build.liquids.add(Liquids.oil,700f);
        }
        Mathf.rand.setSeed(1111);
        Fires.create(t);
        return t;
    }

    static List<Fire> active() {
        var list=new ArrayList<Fire>();
        for(Tile cell:Vars.world.tiles){
            Fire f=Fires.get(cell);
            if(f!=null && f.isAdded()) list.add(f);
        }
        return list;
    }

    static void tick() {
        var order=active();
        order.sort(Comparator.comparingInt(f->f.id));
        for(int i=0;i<order.size();i++) {
            Fire f=order.get(i);
            f.update();
            for(Fire next:active()) if(!order.contains(next)) order.add(next);
        }
    }

    static void check(DataInputStream data, String label, Fire fire) throws IOException {
        var buffer=new ByteArrayOutputStream();
        fire.writeSync(new Writes(new DataOutputStream(buffer)));
        byte[] expected=buffer.toByteArray();
        byte[] rust=data.readNBytes(expected.length);
        if(!Arrays.equals(rust,expected)) {
            var record=new DataInputStream(new ByteArrayInputStream(rust));
            throw new AssertionError(label+" mismatch byte="+Arrays.mismatch(rust,expected)
                +" Oxide lifetime="+record.readFloat()+" tile="+record.readInt()+" clock="+record.readFloat()
                +" JAR lifetime="+fire.lifetime+" tile="+fire.tile.pos()+" clock="+fire.time);
        }
        try(var in=new DataInputStream(new ByteArrayInputStream(rust))) {
            fire.readSync(new Reads(in));
            if(in.read()!=-1) throw new AssertionError(label+" extra sync bytes");
        }
        bodies++;
    }

    public static void main(String[] args) throws IOException {
        CheckTerrain.init();
        try(var data=new DataInputStream(Files.newInputStream(Path.of(args[0],"fires.bin")))){
            for(int mode=0;mode<8;mode++){
                Tile center=init(mode);
                for(int i=1;i<=550;i++){
                    String label="mode="+mode+" tick="+i;
                    tick();
                    var list=active();
                    list.sort(Comparator.comparingInt(f->f.tile.pos()));
                    CheckTerrain.equal(label+" count",data.readInt(),list.size());
                    for(Fire f:list) check(data,label,f);
                    CheckTerrain.equal(label+" health",data.readFloat(),center.build==null?-1:center.build.health);
                    CheckTerrain.equal(label+" shots",data.readInt(),Groups.bullet.size());
                }
            }
            if(data.read()!=-1) throw new AssertionError("Trailing fire records");
        }
        System.out.println("OK Fire.writeSync cases=8 ticks=550 bodies="+bodies);
    }
}
