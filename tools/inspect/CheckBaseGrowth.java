import arc.Core;
import arc.math.Mathf;
import arc.struct.IntSet;
import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.io.TypeIO;
import mindustry.world.Tile;

public final class CheckBaseGrowth {
    static int cases,steps,issued,tiles,routes,errors;
    static String key,problem;
    static void check(String field,long rust,long jar){
        if(rust!=jar && problem==null)problem=key+" "+field+" Rust="+rust+" JAR="+jar;
    }

    static void core(int pos, int block, Team team){
        var tile=Vars.world.tile(pos);
        tile.setBlock(Vars.content.block(block),team,0);
        tile.build.onProximityUpdate();
        Vars.indexer.addIndex(tile);
    }

    static void run(DataInputStream in)throws Exception{
        int mode=in.readInt(),terrain=in.readInt(),seed=in.readInt(),ticks=in.readInt();
        int home=in.readInt(),foe=in.readInt(),spawn=in.readInt();
        problem=null;
        Groups.clear();
        Time.clear();Time.delta=1;Time.time=0;
        Vars.state=new GameState();
        Vars.state.set(GameState.State.playing);
        Vars.indexer=new BlockIndexer();
        Vars.pathfinder=new Pathfinder();
        Vars.spawner=new WaveSpawner();
        Team team=Team.crux;
        var r=Vars.state.rules;
        r.waves=true;
        r.attackMode=true;
        r.wavesSpawnAtCores=false;
        r.enemyCoreBuildRadius=mode==5?144:0;
        r.borderDarkness=mode!=2;
        team.rules().aiCoreSpawn=false;
        team.rules().buildAi=true;
        team.rules().buildAiTier=new float[]{0,.17f,.5f,.8f,1,.6f}[mode];
        for(int y=0;y<120;y++)for(int x=0;x<144;x++){
            Vars.world.tiles.set(x,y,new Tile(x,y,in.readShort(),in.readShort(),in.readShort()));
        }
        core(home,mode%2==0?339:340,team);
        boolean hasSpawn=mode==1 || mode>=3;
        if(hasSpawn){
            Vars.spawner.getSpawns().add(Vars.world.tile(spawn));
            core(foe,339,Team.sharded);
        }
        Vars.state.teams.updateTeamStats();
        CheckPathfinder.pack();
        if(hasSpawn){
            var field=Vars.pathfinder.getField(team,Pathfinder.costGround,Pathfinder.fieldCore);
            var preload=Pathfinder.class.getDeclaredMethod("preloadPath",Pathfinder.Flowfield.class);
            preload.setAccessible(true);
            preload.invoke(Vars.pathfinder,field);
            if(!field.hasCompleteWeights() || !field.hasTargets())throw new AssertionError("missing field");
        }
        var ai=team.data().buildAi=new BaseBuilderAI(team.data());
        var scan=BaseBuilderAI.class.getDeclaredField("calculating");
        scan.setAccessible(true);
        var path=BaseBuilderAI.class.getDeclaredField("path");
        path.setAccessible(true);
        var plans=team.data().plans;
        Mathf.rand.setSeed(seed);
        int clear=0;
        for(int t=1;t<=ticks;t++){
            Time.time=t;
            if(t==clear)plans.clear();
            boolean empty=plans.isEmpty();
            ai.update();
            key="mode="+mode+" terrain="+terrain+" tick="+t;
            check("scanning",in.readBoolean()?1:0,scan.getBoolean(ai)?1:0);
            int size=((IntSet)path.get(ai)).size;
            check("path",in.readInt(),size);
            if(size>0 && t==ticks)routes++;
            int n=in.readInt();
            check("plans",n,plans.size);
            boolean fresh=in.readBoolean();
            boolean accepted=empty&&!plans.isEmpty();
            if(accepted)clear=t+17;
            check("new plan",fresh?1:0,accepted?1:0);
            if(fresh){
                issued++;
                for(int i=0;i<n;i++){
                    int x=in.readShort(),y=in.readShort(),block=in.readShort(),dir=in.readShort();
                    var config=in.readNBytes(in.readInt());
                    if(i<plans.size){
                        var plan=plans.get(i);
                        check("x",x,plan.x);
                        check("y",y,plan.y);
                        check("block",block,plan.block.id);
                        check("rotation",dir,plan.rotation);
                        var bytes=new ByteArrayOutputStream();
                        TypeIO.writeObject(Writes.get(new DataOutputStream(bytes)),plan.config);
                        check("config",Arrays.equals(config,bytes.toByteArray())?1:0,1);
                    }
                    tiles++;
                }
            }
            check("seed0",in.readLong(),Mathf.rand.getState(0));
            check("seed1",in.readLong(),Mathf.rand.getState(1));
            steps++;
        }
        if(problem!=null){
            errors++;
            System.out.println(problem);
        }
        cases++;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckPathfinder.init(144,120);
        Core.files=new arc.mock.MockFiles();
        Core.graphics=new arc.mock.MockGraphics();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Vars.collisions=new mindustry.entities.EntityCollisions();
        Groups.resize(-250,-250,1652,1460);
        Vars.bases=new BaseRegistry();
        Vars.bases.load();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"base-growth.bin"))))){
            while(in.available()>0)run(in);
        }
        if(errors!=0 || issued==0 || routes==0)throw new AssertionError("base AI errors="+errors+" issued="+issued+" routes="+routes);
        System.out.println("OK base growth build="+Version.buildString()+" cases="+cases+" ticks="+steps+" routes="+routes+" designs="+issued+" tiles="+tiles);
    }
}
