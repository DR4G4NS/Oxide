import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.world.blocks.defense.Door.DoorBuild;

/** Exercise Unit.move through the generated movement component of each type. */
public final class CheckCollision {
    public static void main(String[] args)throws Exception{
        Version.init(); CheckTerrain.init();
        Vars.world.resize(40,40).fill();
        for(var tile:Vars.world.tiles) tile.setFloor(Vars.content.block(33).asFloor());
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"unit-contact.bin"))))){
            int sites=in.readInt();
            for(int i=0;i<sites;i++){
                var tile=Vars.world.tile(in.readInt());
                tile.setFloor(Vars.content.block(in.readShort()).asFloor());
                tile.setBlock(Vars.content.block(in.readShort()),Team.sharded,0);
                tile.data=in.readByte();
                boolean open=in.readBoolean();
                if(tile.build instanceof DoorBuild b)b.open=open;
            }
            int errors=0, cases=in.readInt();
            for(int i=0;i<cases;i++){
                var u=Vars.content.unit(in.readShort()).create(Team.sharded);
                float x=in.readFloat(),y=in.readFloat();
                u.set(x,y);
                u.elevation=in.readFloat();
                float dx=in.readFloat(),dy=in.readFloat(),nx=in.readFloat(),ny=in.readFloat();
                u.move(dx,dy);
                if(nx!=u.x||ny!=u.y){
                    if(errors++<6)System.err.println(u.type+" h="+u.elevation+" from="+x+","+y+" vector="+dx+","+dy+" Oxide="+nx+","+ny+" JAR="+u.x+","+u.y);
                }
            }
            if(errors!=0||in.read()!=-1)throw new AssertionError("contact mismatches="+errors);
            System.out.println("OK Unit.move build="+Version.buildString()+" cases="+cases);
        }
    }
}
