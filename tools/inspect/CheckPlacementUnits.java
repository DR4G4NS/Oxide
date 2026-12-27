import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Build;

/** Compare placement against the official unit tree, including exact tile edges. */
public final class CheckPlacementUnits {
    public static void main(String[] args)throws Exception{
        CheckBuilderOrders.setup();
        int count=0,blocked=0,errors=0;
        Unit u=null;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"ground-contact.bin"))))){
            while(in.available()>0){
                var type=Vars.content.unit(in.readShort());
                var team=Team.get(in.readUnsignedByte());
                var block=Vars.content.block(in.readShort());
                if(u==null||u.type!=type){
                    Groups.unit.clear();
                    u=type.create(team);
                    Groups.unit.add(u);
                }
                u.team=team;
                u.elevation=in.readFloat();
                u.set(in.readFloat(),in.readFloat());
                Groups.unit.tree().clear();
                Groups.unit.tree().insert(u);
                boolean occupied=!Build.checkNoUnitOverlap(block,68,68);
                if(in.readBoolean()!=occupied&&errors++<12){
                    System.err.println(block.name+" "+type.name+" at "+u.x+","+u.y+" z="+u.elevation+" expected blocked="+occupied);
                }
                if(occupied)blocked++;
                count++;
            }
        }
        if(errors!=0)throw new AssertionError("contact errors="+errors+" cases="+count+" blocked="+blocked);
        System.out.println("OK placement units build="+Version.buildString()+" cases="+count+" blocked="+blocked);
    }
}
