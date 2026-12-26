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
        var field=PhysicsProcess.class.getDeclaredField("physics");
        field.setAccessible(true);
        Object[] layers=(Object[])field.get(Vars.unitPhysics);
        for(int i=0;i<layers.length;i++){
            var stream=layers[i].getClass().getDeclaredField("rand");
            stream.setAccessible(true);
            ((Rand)stream.get(layers[i])).setSeed(7100+i);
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
        for(int tick=0;tick<100;tick++){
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
        }finally{
            Vars.mainExecutor.shutdownNow();
        }
        System.out.println("OK physics build="+Version.buildString()+" ticks="+ticks+" bodies="+bodies);
    }
}
