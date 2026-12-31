import arc.Core;
import arc.math.Rand;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.concurrent.*;
import mindustry.Vars;
import mindustry.async.PhysicsProcess;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Sample the real asynchronous physics step through begin(), keeping
 * each layer's private stream reproducible for exactly coincident units. */
public final class CheckPhysics {
    static int ticks,bodies;

    static void seed()throws Exception{
        seed(7100L);
    }

    static void seed(long first)throws Exception{
        var field=PhysicsProcess.class.getDeclaredField("physics");
        field.setAccessible(true);
        Object[] layers=(Object[])field.get(Vars.unitPhysics);
        for(int i=0;i<layers.length;i++){
            var stream=layers[i].getClass().getDeclaredField("rand");
            stream.setAccessible(true);
            ((Rand)stream.get(layers[i])).setSeed(first+i);
        }
    }

    static void trace(DataInputStream in)throws Exception{
        int floor=in.readShort();
        boolean wall=in.readBoolean();
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Groups.init();
        Groups.resize(-250,-250,820,820);
        for(int y=0;y<40;y++)for(int x=0;x<40;x++){
            int block=wall && x==20 && y>=3 && y<35 && y%8!=0?80:0;
            Vars.world.tiles.set(x,y,new Tile(x,y,floor,0,block));
        }
        CheckPathfinder.pack();
        Vars.unitPhysics=new PhysicsProcess();
        Vars.unitPhysics.init();
        seed();
        Unit[] units=new Unit[in.readInt()];
        for(int i=0;i<units.length;i++){
            var u=Vars.content.unit(in.readShort()).create(Team.sharded);
            u.set(in.readFloat(),in.readFloat());
            units[i]=u;
        }
        int duration=in.readInt();
        if(duration!=100 && duration!=420)throw new AssertionError("duration="+duration);
        for(int tick=0;tick<duration;tick++){
            // 160.5 inserts newly added bodies directly into the live layer.
            // Let its worker finish before mutating the roster, or the same
            // input races with a previous frame. 160.9 queues adds itself.
            if(Version.build==160 && Version.revision==5){
                Vars.mainExecutor.submit(()->{}).get(5,TimeUnit.SECONDS);
            }
            for(var u:units){
                int action=in.readByte();
                if(action==1)u.add();
                if(action==2)u.remove();
                if(u.isAdded()){
                    u.elevation=in.readFloat();
                    u.x+=in.readFloat();
                    u.y+=in.readFloat();
                }
            }
            for(int left=in.readInt();left>0;left--){
                Unit u=units[in.readInt()];
                if(!u.isAdded())throw new AssertionError("absent before removal");
                u.remove();
            }
            Vars.unitPhysics.begin();
            int live=0;
            int expected=in.readInt();
            for(int i=0;i<units.length;i++){
                Unit u=units[i];
                if(!u.isAdded())continue;
                String key="frame="+ticks+" unit="+i+" "+u.type;
                CheckTerrain.equal(key+" x",in.readFloat(),u.x);
                CheckTerrain.equal(key+" y",in.readFloat(),u.y);
                live++;
            }
            if(expected!=live)throw new AssertionError("active bodies="+live+" expected="+expected);
            bodies+=live;
            ticks++;
        }
        Vars.mainExecutor.submit(()->{}).get(5,TimeUnit.SECONDS);
    }

    static int displaced, observations;

    /** Like the load client, send control input without claiming an avatar ID.
     * Remote units at the same point take a real parallel contact step. */
    static void overlap(DataInputStream in)throws Exception{
        Vars.mainExecutor.submit(()->{}).get(5,TimeUnit.SECONDS);
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Groups.init();
        Groups.resize(-250,-250,820,820);
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Vars.unitPhysics=new PhysicsProcess();
        Vars.unitPhysics.init();
        seed();
        var players=new Player[in.readInt()];
        for(int i=0;i<players.length;i++){
            var p=Player.create();
            p.team(Team.sharded);
            p.con=new CheckPlayerMotion.Local();
            p.con.player=p;
            p.add();
            var u=mindustry.content.UnitTypes.gamma.create(p.team());
            u.set(160,160);
            u.spawnedByCore=true;
            u.add();
            p.unit(u);
            players[i]=p;
        }
        for(int tick=0;tick<384;tick++){
            if(tick%3==0){
                for(var p:players){
                    NetServer.clientSnapshot(p,tick+1,-1,false,0,0,0,0,0,0,0,0,null,
                        false,false,false,true,null,0,null,0,0,0,0);
                }
            }
            Vars.unitPhysics.begin();
            Groups.player.update();
            for(var p:players){
                String key="ships="+players.length+" step="+tick+" id="+p.id;
                CheckTerrain.equal(key+" player x",in.readFloat(),p.x);
                CheckTerrain.equal(key+" player y",in.readFloat(),p.y);
                var u=p.unit();
                u.interpolate();
                CheckTerrain.equal(key+" ship x",160f,u.x);
                CheckTerrain.equal(key+" ship y",160f,u.y);
                if(u.x!=p.x || u.y!=p.y)displaced++;
                observations++;
            }
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Core.audio=new arc.mock.MockAudio();
        Core.graphics=new arc.mock.MockGraphics();
        Core.camera=new arc.graphics.Camera();
        Vars.collisions=new EntityCollisions();
        Vars.mainExecutor=Executors.newSingleThreadExecutor();
        Time.delta=1f;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"physics.bin"))))){
            while(in.available()>0)trace(in);
            Vars.netServer=new NetServer();
            try(var group=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"overlap.bin"))))){
                while(group.available()>0)overlap(group);
            }
        }finally{
            Vars.mainExecutor.shutdownNow();
        }
        System.out.println("OK physics build="+Version.buildString()+" ticks="+ticks+" bodies="+bodies
            +" remote="+observations+" displaced="+displaced);
    }
}
