import arc.math.geom.Vec2;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.Mechc;
import mindustry.gen.Groups;
import mindustry.world.Tile;

/** Exercise the actual mech component with controlled strides, slides and idle ticks. */
public final class CheckMechs {
    static int changes,ticks;
    static void trace(DataInputStream in)throws Exception{
        var u=Vars.content.unit(in.readShort()).create(Team.sharded);
        var m=(Mechc)u;
        u.controller(new AIController(){
            @Override public void updateUnit(){}
        });
        for(int tick=0;tick<960;tick++){
            boolean walk=in.readBoolean();
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            u.rotation=in.readFloat();
            u.set(160f,160f);
            if(walk)u.moveAt(new Vec2(1f,0f));
            u.vel.setZero();
            u.deltaX=in.readFloat();
            u.deltaY=in.readFloat();
            float previous=m.baseRotation();
            u.update();
            CheckTerrain.equal(u.type+" tick="+tick,in.readFloat(),m.baseRotation());
            if(previous!=m.baseRotation())changes++;
            ticks++;
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();CheckTerrain.init();
        Vars.world.resize(40,40).fill();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Groups.resize(-250,-250,820,820);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"mech-feet.bin"))))){
            for(int i=0;i<10;i++)trace(in);
            if(in.read()!=-1)throw new AssertionError("trailing step data");
        }
        System.out.println("OK mech steps build="+Version.buildString()+" ticks="+ticks+" turns="+changes);
    }
}
