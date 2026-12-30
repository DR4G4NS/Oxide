import arc.math.geom.Vec2;
import java.io.*;
import java.nio.file.*;
import java.util.concurrent.*;
import mindustry.Vars;
import mindustry.ai.types.CommandAI;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.input.InputHandler;
import mindustry.world.Tile;

/** Compare complete multi-packet orders through the original InputHandler. */
public final class CheckFormation {
    static int count, clipped, descending;
    static void trace(DataInputStream in,Player player) throws Exception {
        int floor=in.readShort();
        boolean obstacles=in.readBoolean();
        int n=in.readInt();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++){
            int block=obstacles && y%7!=0 && (x==22||x==13)?80:0;
            Vars.world.tiles.set(x,y,new Tile(x,y,floor,0,block));
        }
        CheckPathfinder.pack();
        var units=new Unit[n];
        for(int i=0;i<n;i++){
            var u=Vars.content.unit(in.readShort()).create(Team.sharded);
            units[i]=u;
            u.id=in.readInt();
            u.set(in.readFloat(),in.readFloat());
            if(in.readBoolean()){
                u.health=-1f;
                descending++;
            }
            Groups.unit.add(u);
        }
        int groups=in.readInt();
        for(int i=0;i<groups;i++){
            int[] ids=new int[in.readInt()];
            for(int j=0;j<ids.length;j++)ids[j]=in.readInt();
            InputHandler.commandUnits(player,ids,null,null,new Vec2(156.5f,151.25f),false,i+1==groups);
        }
        // The executor is serial. Its barrier runs after all submitted formations.
        Vars.mainExecutor.submit(()->{}).get(5,TimeUnit.SECONDS);
        var finish=CommandAI.class.getDeclaredMethod("finishPath");
        finish.setAccessible(true);
        for(int i=0;i<n;i++){
            var u=units[i];
            var ai=u.command();
            String at="formation "+count+" n="+n+" i="+i+" "+u.type;
            if(ai.group==null || !ai.group.valid)throw new AssertionError(at+" missing group");
            CheckTerrain.equal(at+" layer",in.readByte(),u.collisionLayer());
            CheckTerrain.equal(at+" target x",156.5f,ai.targetPos.x);
            CheckTerrain.equal(at+" target y",151.25f,ai.targetPos.y);
            var old=ai.group.originalPositions;
            var pos=ai.group.positions;
            int k=ai.groupIndex*2;
            CheckTerrain.equal(at+" original x",in.readFloat(),old[k]);
            CheckTerrain.equal(at+" original y",in.readFloat(),old[k+1]);
            CheckTerrain.equal(at+" x",in.readFloat(),pos[k]);
            CheckTerrain.equal(at+" y",in.readFloat(),pos[k+1]);
            if(old[k]!=pos[k] || old[k+1]!=pos[k+1])clipped++;
            InputHandler.commandUnits(player,new int[]{u.id},null,null,new Vec2(123.5f,120.25f),true,true);
            finish.invoke(ai);
            CheckTerrain.equal(at+" queued x",in.readFloat(),ai.group.positions[k]);
            CheckTerrain.equal(at+" queued y",in.readFloat(),ai.group.positions[k+1]);
            InputHandler.commandUnits(player,new int[]{u.id},null,null,new Vec2(222f,120.25f),true,true);
            if(ai.commandQueue.size!=1)throw new AssertionError(at+" missing queue");
            if(u.health>0)u.vel.set(.625f,-.375f);
            InputHandler.setUnitStance(player,new int[]{u.id},mindustry.ai.UnitStance.stop,u.id%2==0);
            if(ai.commandQueue.any()||ai.targetPos!=null||ai.attackTarget!=null)
                throw new AssertionError(at+" retained order");
            CheckTerrain.equal(at+" stopped vx",in.readFloat(),u.vel.x);
            CheckTerrain.equal(at+" stopped vy",in.readFloat(),u.vel.y);
            count++;
            Groups.unit.remove(u);
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Vars.mainExecutor=Executors.newSingleThreadExecutor();
        var player=Player.create();
        player.name="formation";
        player.team(Team.sharded);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"formation-"+Version.buildString()+".bin"))))){
            while(in.available()>0)trace(in,player);
            new CheckOrderTargets().run(Path.of(args[0]), player);
        }finally{
            Vars.mainExecutor.shutdownNow();
        }
        System.out.println("OK command formations build="+Version.buildString()+" members="+count+" clipped="+clipped+" descending="+descending+" stopped="+count);
    }
}
