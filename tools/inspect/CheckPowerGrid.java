import java.nio.file.*;
import java.io.*;
import arc.struct.Seq;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;

/** Use initialized building modules to check every pair, including
 * consumers which are disabled or do not currently need power. */
public final class CheckPowerGrid {
    static Building build(int type,int x){
        var block=Vars.content.block(type);
        var b=block.newBuilding().create(block,Team.sharded);
        b.tile=Vars.world.tile(x,12);
        b.tile.build=b;
        b.set(b.tile.worldx(),b.tile.worldy());
        if(b.power==null)throw new AssertionError("power module "+block);
        return b;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        var dir=Path.of(args[0]);
        CheckWorldSave.setup(dir);
        Vars.world.resize(32,32).fill();
        var blocks=Vars.content.blocks().select(b->b.hasPower);
        int n=blocks.size, cases=0,connected=0;
        var left=new Building[n];
        var right=new Building[n];
        for(int i=0;i<n;i++){
            left[i]=build(blocks.get(i).id,12);
            right[i]=build(blocks.get(i).id,13);
        }
        var edges=new Seq<Building>();
        try(var data=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("power-grid.bin"))))){
            if(data.readInt()!=n)throw new AssertionError("block count "+n);
            for(var block:blocks)if(data.readShort()!=block.id)throw new AssertionError("identity "+block);
            for(var a:left)for(var b:right){
                a.tile.build=a;
                b.tile.build=b;
                for(int mode=0;mode<5;mode++){
                    a.team=Team.sharded;
                    b.team=mode==4?Team.crux:Team.sharded;
                    a.enabled=b.enabled=mode!=1;
                    a.proximity.clear();
                    b.proximity.clear();
                    a.power.links.clear();
                    b.power.links.clear();
                    if(mode!=2){
                        a.proximity.add(b);
                        b.proximity.add(a);
                    }
                    if(mode>=3){
                        a.power.links.add(b.pos());
                        b.power.links.add(a.pos());
                    }
                    boolean link=a.getPowerConnections(edges).contains(b,true);
                    if(b.getPowerConnections(edges).contains(a,true)!=link || data.readBoolean()!=link){
                        throw new AssertionError("edge "+a.block+" / "+b.block+" mode="+mode+" expected "+link);
                    }
                    if(link)connected++;
                    cases++;
                }
            }
            if(data.read()!=-1)throw new AssertionError("trailing power pairs");
        }
        System.out.println("OK power grid build="+Version.buildString()+" blocks="+n+" pairs="+cases+" connected="+connected);
    }
}
