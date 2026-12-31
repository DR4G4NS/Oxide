import arc.util.Time;
import arc.math.Mathf;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.gen.*;
import mindustry.game.Team;
import mindustry.net.NetConnection;
import mindustry.net.Administration.Config;
import mindustry.world.Tile;

/** Submit movement to NetServer through an in-process connection at the elapsed-time cap. */
public final class CheckPlayerMotion {
    static class Local extends NetConnection {
        Local(){super("local");}
        public void send(Object packet,boolean reliable){}
        public void close(){}
    }
    static int count,mechs,corrections;

    static void run(DataInputStream in)throws Exception{
        var p=Vars.player;
        var kind=Vars.content.unit(in.readShort());
        var unit=kind.create(Team.sharded);
        unit.id=3000+kind.id;
        unit.set(512,512);
        unit.add();
        p.unit(unit);
        for(int i=0;i<96;i++){
            String label=kind+" tick="+i;
            boolean strict=in.readBoolean();
            Config.strict.set(strict);
            unit.set(512f,512f);
            unit.elevation=in.readFloat();
            unit.rotation=in.readFloat();
            unit.vel.set(in.readFloat(),in.readFloat());
            float x=in.readFloat(),y=in.readFloat(),angle=in.readFloat(),base=in.readFloat();
            float vx=in.readFloat(),vy=in.readFloat();
            CheckTerrain.equal(label+" speed",in.readFloat(),unit.speed());
            p.con.lastReceivedClientTime=Time.millis()-3000;
            NetServer.clientSnapshot(p,++count,unit.id,false,x,y,25,30,angle,base,vx,vy,null,
                true,true,false,true,null,0,null,0f,0f,64f,64f);
            unit.snapSync();
            CheckTerrain.equal(label+" x",in.readFloat(),unit.x);
            CheckTerrain.equal(label+" y",in.readFloat(),unit.y);
            CheckTerrain.equal(label+" angle",in.readFloat(),unit.rotation);
            CheckTerrain.equal(label+" vx",in.readFloat(),unit.vel.x);
            CheckTerrain.equal(label+" vy",in.readFloat(),unit.vel.y);
            if(unit instanceof Mechc mech){
                CheckTerrain.equal(label+" base",in.readFloat(),mech.baseRotation());
                mechs++;
            }
            if(p.shooting!=in.readBoolean())throw new AssertionError(label+" trigger");
            if(p.boosting!=in.readBoolean())throw new AssertionError(label+" boost");
            boolean corrected=strict&&!Mathf.within(x,y,unit.x,unit.y,112f);
            if(corrected!=in.readBoolean())throw new AssertionError(label+" correction");
            if(corrected)corrections++;
        }
        p.clearUnit();
        unit.remove();
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        Vars.world.resize(136,136).fill();
        for(int y=0;y<136;y++)for(int x=0;x<136;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,x==68&&y>=56&&y<=76?216:0));
        Groups.resize(-250,-250,1588,1588);
        Vars.netServer=new NetServer();
        Vars.player.team(Team.sharded);
        Vars.player.con=new Local();
        Vars.player.con.player=Vars.player;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"controlled.bin"))))){
            while(in.available()>0)run(in);
        }
        System.out.println("OK player motion build="+Version.buildString()+" snapshots="+count+" mechs="+mechs+" corrections="+corrections
            +new CheckInterpolation().run(Path.of(args[0])));
    }
}
