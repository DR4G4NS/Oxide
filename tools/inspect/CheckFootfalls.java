import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Hold the other units' controllers still to measure footfall damage,
 * impulses, barrier repulsion, delayed wall hits and removed scenery. */
public final class CheckFootfalls {
    static int tick, contacts, cleared;
    static String key;
    static float error;
    static void check(DataInputStream in,String name,float expected)throws IOException{
        float actual=in.readFloat();
        float diff=Math.abs(actual-expected);
        error=Math.max(error,diff);
        if(actual!=expected)throw new AssertionError(key+" t="+tick+" "+name+" Oxide="+actual+" JAR="+expected);
    }
    static void run(DataInputStream in)throws Exception{
        int kind=in.readShort(),id=in.readInt();
        boolean disarmed=in.readBoolean(),charged=in.readBoolean(),unloaded=in.readBoolean();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.state.rules.unitCap=1000;
        for(int x=0;x<64;x++)for(int y=0;y<64;y++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,107));
        Tile wall=Vars.world.tile(30,30);
        wall.setBlock(Vars.content.block(216),Team.crux,0);
        Vars.indexer.addIndex(wall);
        wall.build.health=320f;
        var u=Vars.content.unit(kind).create(Team.sharded);
        key=u.type.name+(disarmed?" disarmed":charged?" shielded":"");
        u.controller(new AIController(){@Override public void updateUnit(){}});
        u.id=id;
        u.set(184f,184f);
        u.rotation=0;
        arc.math.Mathf.rand.setSeed(id);
        u.add();
        if(unloaded){u.unloaded();key+=" unloaded";}
        // Compare footfalls twice on Tecta, with and without repulsion.
        for(var ability:u.abilities)if(!charged && ability instanceof mindustry.entities.abilities.ShieldArcAbility)
            ability.data=-10000f;
        u.updateLastPosition();
        var walker=(Legsc)u;
        int[][] bodies={{0,2,206,196},{1,2,244,269},{15,2,207,196},{0,1,206,196},{0,2,237,241},{0,2,280,280}};
        Unit[] others=new Unit[bodies.length];
        for(int i=0;i<bodies.length;i++){
            int[] b=bodies[i];
            var v=Vars.content.unit(b[0]).create(Team.get(b[1]));
            v.set(b[2],b[3]);
            v.health=10000;
            if(i==4)v.shield=100f;
            v.add();
            others[i]=v;
        }
        float[] previous=new float[bodies.length];
        java.util.Arrays.fill(previous,10000f);
        int clearedNow=0;
        for(tick=0;tick<600;tick++){
            Time.delta=1f;
            Time.update();
            Time.time=1000f+tick;
            for(var other:others)other.vel.setZero();
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            u.vel.set(new float[]{0.75f,0,-0.75f,0}[tick/150],new float[]{0,0.75f,0,-0.75f}[tick/150]);
            u.disarmed=disarmed;
            u.update();
            check(in,"x",u.x);
            check(in,"y",u.y);
            check(in,"stride",walker.totalLength());
            check(in,"base rotation",walker.baseRotation());
            int n=0;
            for(var leg:walker.legs()){
                check(in,"foot "+n+" x",leg.base.x);
                check(in,"foot "+n+" y",leg.base.y);
                n++;
            }
            for(int i=0;i<others.length;i++){
                Unit o=others[i];
                if(previous[i]!=o.health)contacts++;
                previous[i]=o.health;
                check(in,"target x "+i,o.x);
                check(in,"target y "+i,o.y);
                check(in,"health "+i,o.health);
                check(in,"shield "+i,o.shield);
                check(in,"vx "+i,o.vel.x);
                check(in,"vy "+i,o.vel.y);
            }
            clearedNow=0;
            for(Tile t:Vars.world.tiles)if(t.block().id==0)clearedNow++;
            int removed=in.readInt();
            if(removed!=clearedNow)throw new AssertionError(key+" t="+tick+" removed Oxide="+removed+" JAR="+clearedNow);
            for(int i=0;i<removed;i++){
                var p=in.readInt();
                if(Vars.world.tile(p).block().id!=0)throw new AssertionError(key+" wrong prop "+p);
            }
            check(in,"wall",wall.build==null?0f:wall.build.health);
        }
        cleared+=clearedNow;
        u.remove();
        for(var other:others)other.remove();
        if(wall.build!=null)wall.build.remove();
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(64,64);
        Vars.collisions=new EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-250,-250,1100,1100);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"footfalls.bin"))))){
            for(int i=0;i<13;i++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing footfall data");
        }
        System.out.println("OK footfalls build="+Version.buildString()+" ticks=7800 contacts="+contacts+" cleared="+cleared+" max-error="+error);
    }
}
