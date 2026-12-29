import arc.math.geom.Vec2;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.ControlPathfinder;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.logic.LExecutor;
import mindustry.world.Tile;

/** Destinations on or beyond the map rectangle, with and without a detour. */
public final class CheckAreaPaths {
    static int routes, samples, errors, moved, rejected;
    static void trace(DataInputStream in)throws Exception{
        var team=Team.get(in.readUnsignedByte());
        var rules=Vars.state.rules;
        rules.defaultTeam=Team.sharded;
        rules.waves=in.readBoolean();
        rules.pvp=in.readBoolean();
        rules.attackMode=false;
        rules.limitMapArea=false;
        var kind=Vars.content.unit(in.readShort());
        boolean wall=in.readBoolean();
        var start=new Vec2(in.readFloat(),in.readFloat());
        var goal=new Vec2(in.readFloat(),in.readFloat());
        for(int y=0;y<40;y++)for(int x=0;x<40;x++){
            var tile=new Tile(x,y,kind.naval?21:33,0,0);
            Vars.world.tiles.set(x,y,tile);
            if(wall&&x==12&&y>=6&&y<=18)tile.setBlock(Vars.content.block(216),team,0);
        }
        CheckPathfinder.pack();
        Vars.controlPath=new ControlPathfinder();
        LExecutor.setMapArea(6,6,23,12);
        var unit=kind.create(team);
        unit.set(start);
        unit.add();
        for(int tick=1;tick<=5;tick++){
            CheckDoorPaths.update();
            var result=Vars.controlPath.getPathPosition(unit,goal,goal);
            boolean move=in.readBoolean(),unreachable=in.readBoolean();
            float x=in.readFloat(),y=in.readFloat();
            int next=in.readInt(),blocked=result.next==null?-1:result.next.pos();
            if(move!=result.move||unreachable!=result.unreachable||x!=result.dest.x||y!=result.dest.y||next!=blocked){
                if(errors++<30)System.err.printf("area %s team=%s pvp=%s %s -> %s wall=%s tick=%d Rust=(%s,%s,%s,%s,%s) JAR=(%s,%s,%s,%s,%s)%n",
                    kind,team,rules.pvp,start,goal,wall,tick,move,unreachable,x,y,next,result.move,result.unreachable,result.dest.x,result.dest.y,blocked);
            }
            if(result.move)moved++;
            if(result.unreachable)rejected++;
            samples++;
            CheckPathfinder.work();
        }
        unit.remove();
        routes++;
    }
    public static void main(String[] args)throws Exception{
        CheckDoorPaths.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"bounds.bin"))))){
            while(in.available()>0)trace(in);
        }
        if(routes!=144||samples!=720||errors!=0||moved==0||rejected==0)
            throw new AssertionError("area paths routes="+routes+" samples="+samples+" differences="+errors);
        System.out.printf("OK area paths build=%s routes=%d samples=%d moved=%d rejected=%d%n",
            Version.buildString(),routes,samples,moved,rejected);
    }
}
