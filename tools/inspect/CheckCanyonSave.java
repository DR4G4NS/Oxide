import java.io.*;
import java.nio.file.*;
import java.util.zip.InflaterInputStream;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Groups;
import mindustry.io.SaveIO;

/** Load the bundled legacy map, then the full native save written by Oxide. */
public final class CheckCanyonSave {
    static void compare(Path dir,String origin)throws IOException{
        int footprint=0,tiles=0,centers=0;
        try(var input=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("canyon-tiles.bin"))))){
            for(int y=0;y<Vars.world.height();y++)for(int x=0;x<Vars.world.width();x++){
                var tile=Vars.world.tile(x,y);
                int floor=input.readShort(), overlay=input.readShort(), block=input.readShort();
                boolean center=input.readBoolean();
                if(tile.floor().id!=floor || tile.overlay().id!=overlay || tile.block().id!=block
                    || center!=(tile.build!=null && tile.isCenter()))
                    throw new IOException(origin+" tile "+x+","+y+" jar="+tile.floor().id+"/"+tile.overlay().id+"/"+tile.block().id+
                        " oxide="+floor+"/"+overlay+"/"+block+" center="+center);
                if(tile.build!=null)footprint++;
                if(center)centers++;
                tiles++;
            }
            if(input.read()!=-1 || tiles!=62500 || footprint!=25 || centers!=1 || Groups.build.size()!=1)
                throw new IOException(origin+" tiles="+tiles+" footprint="+footprint+" centers="+centers);
        }
        var b=Vars.world.build(124,35);
        if(b.team!=Team.sharded || b.block.id!=341 || b.health!=4000 || b.rotation!=0 || b.items.total()!=20000)
            throw new IOException(origin+" core="+b+" health="+b.health+" items="+b.items);
        for(int id:new int[]{0,1,2,3,6,7,9,10,11,12})
            if(b.items.get(Vars.content.item(id))!=2000)throw new IOException(origin+" missing item "+id);
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        var dir=Path.of(args[0]);
        CheckWorldSave.setup(dir);
        try(var input=new InflaterInputStream(Vars.class.getResourceAsStream("/maps/default/canyon.msav"))){
            SaveIO.load(input,Vars.world.context);
        }
        compare(dir,"Save2");
        CheckWorldSave.load(dir.resolve("canyon-current.msav"));
        compare(dir,"Save13");
        System.out.println("OK canyon build="+Version.buildString()+" tiles=62500 footprint=25 items=20000 versions=2,13");
    }
}
