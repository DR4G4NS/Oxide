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
    static String contacts(Path dir) throws Exception {
        int blocks=0, cells=0, links=0, missed=0;
        var seen = new java.util.HashSet<Integer>();
        var edges = new Seq<Building>();
        var source = build(mindustry.content.Blocks.phaseConveyor.id,4);
        try (var data = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("power-contacts.bin"))))) {
            for (var block : Vars.content.blocks()) {
                if (!block.hasPower || block instanceof mindustry.world.blocks.power.BeamNode) continue;
                if (data.readShort()!=block.id) throw new AssertionError("contact block " + block);
                blocks++;
                var target=build(block.id,20);
                seen.clear();
                target.tile.getLinkedTilesAs(block, tile -> {
                    tile.build=target;
                    seen.add(tile.pos());
                });
                int count=data.readInt();
                if (count!=seen.size()) throw new AssertionError("footprint " + block);
                for (int n=0;n<count;n++) {
                    int cell=data.readInt();
                    if (!seen.remove(cell) || Vars.world.build(cell)!=target)
                        throw new AssertionError("unexpected target cell " + cell + " for " + block);
                    cells++;
                    source.power.links.clear();
                    source.power.links.add(cell);
                    for (var team:new Team[]{Team.sharded,Team.crux}) {
                        target.team=team;
                        boolean connected=source.getPowerConnections(edges).contains(target,true);
                        if (data.readBoolean()!=connected) missed++;
                        if (connected) links++;
                    }
                    if (data.readInt()!=source.power.links.first()) missed++;
                }
                target.tile.getLinkedTilesAs(block, tile -> { tile.build=null; });
            }
            if (data.read()!=-1) throw new AssertionError("trailing power contacts");
        }
        if (missed!=0) throw new AssertionError("contact differences="+missed+" blocks="+blocks+" cells="+cells+" links="+links);
        return " footprints="+blocks+" cells="+cells+" contacts="+links;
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
        System.out.println("OK power grid build="+Version.buildString()+" blocks="+n+" pairs="+cases+" connected="+connected+contacts(dir));
    }
}
