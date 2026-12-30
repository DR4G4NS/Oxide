import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Compare steering, acquisition cadence and real mount states. Bullets
 * are discarded after launch so both simulations see identical targets. */
public final class CheckRepairOrders {
    static int tick, ticks, triggers, launches;
    static String label;
    static void check(DataInputStream in,String field,float expected)throws IOException{
        float actual=in.readFloat();
        if(actual!=expected)throw new AssertionError(label+" t="+tick+" "+field+" Oxide="+actual+" JAR="+expected);
    }

    static Building place(int x, int y, int block){
        var tile=Vars.world.tile(x,y);
        tile.setBlock(Vars.content.block(block),Team.sharded,0);
        Vars.indexer.addIndex(tile);
        return tile.build;
    }
    static void set(Building b, boolean broken){
        b.health=broken?20f:b.maxHealth;
        Vars.indexer.notifyHealthChanged(b);
    }
    static void run(DataInputStream in,int kind,int mode)throws Exception{
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Vars.indexer=new BlockIndexer();
        for(int j=0;j<112;j++)for(int i=0;i<112;i++)
            Vars.world.tiles.set(i,j,new Tile(i,j,33,0,0));
        var u=Vars.content.unit(kind).create(Team.sharded);
        u.set(480f,445f);
        u.rotation=137f;
        u.id=in.readInt();
        label=u.type.name+" #"+mode;
        u.add();
        u.updateLastPosition();
        var ai=u.command();
        ai.command(UnitCommand.repairCommand);
        if(mode==1)ai.setStance(UnitStance.holdPosition);
        if(mode==2)ai.setStance(UnitStance.holdFire);
        var core=place(20,20,339);
        Vars.state.teams.registerCore((mindustry.world.blocks.storage.CoreBlock.CoreBuild)core);
        var a=place(mode==4?60:72,56,216);
        var b=place(28,83,217);
        set(a, mode==1||mode==2||mode==4);
        set(b, mode<3);
        var foe=Vars.content.unit(0).create(Team.crux);
        foe.set(506f,487f);
        foe.add();
        if(u.closestCore()!=core)throw new AssertionError("core not available");
        for(int t=1;t<=600;t++){
            Time.delta=1f;
            Time.update();
            Time.time=1000f+t;
            if(t==163)set(a,false);
            if(t==253)set(b,false);
            if(t==409 && mode<3)set(a,true);
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            // Reproducible initial search phase for the command controller.
            if(t==1)arc.math.Mathf.rand.setSeed(1111);
            u.update();
            ticks++;
            tick=t;
            check(in,"x",u.x);
            check(in,"y",u.y);
            check(in,"vx",u.vel.x);
            check(in,"vy",u.vel.y);
            check(in,"rotation",u.rotation);
            check(in,"aimX",u.aimX);
            check(in,"aimY",u.aimY);
            if(u.isShooting!=in.readBoolean())throw new AssertionError(label+" trigger t="+t);
            if(u.isShooting)triggers++;
            for(int i=0;i<u.mounts.length;i++){
                var m=u.mounts[i];
                boolean shoot=in.readBoolean(),rotate=in.readBoolean();
                if(m.shoot!=shoot||m.rotate!=rotate)throw new AssertionError(label+" mount "+i+" t="+t+" expected "+m.shoot+"/"+m.rotate);
                check(in,"aimX["+i+"]",m.aimX);
                check(in,"aimY["+i+"]",m.aimY);
                check(in,"reload["+i+"]",m.reload);
                check(in,"rotation["+i+"]",m.rotation);
            }
            int spawned=in.readInt();
            if(Groups.bullet.size()!=spawned)throw new AssertionError(label+" t="+t+" launches Oxide="+spawned+" JAR="+Groups.bullet.size());
            launches+=spawned;
            // clear() calls Bullet.remove. Suppress impact-on-despawn so
            // Quad cannot damage the stationary threat during cleanup.
            for(var bullet:Groups.bullet)bullet.hit=true;
            Groups.bullet.clear();
            if(foe.dead||foe.health!=foe.maxHealth)throw new AssertionError("unexpected target damage");
        }
        u.remove();foe.remove();a.remove();b.remove();core.remove();
    }
    static int first(DataInputStream in, int kind, int owner, long seed) throws IOException {
        Time.clear();
        Time.time=0;
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Vars.indexer=new BlockIndexer();
        for(int j=0;j<112;j++)for(int i=0;i<112;i++)
            Vars.world.tiles.set(i,j,new Tile(i,j,33,0,0));
        Team team = Team.get(owner);
        var u=Vars.content.unit(kind).create(team);
        u.set(68f,68f);
        u.id=800;
        if (!u.isCommandable()) throw new AssertionError("CommandAI missing");
        u.add();
        u.updateLastPosition();
        u.command().command(UnitCommand.repairCommand);
        int first=0;
        var site=Vars.world.tile(20,8);
        arc.math.Mathf.rand.setSeed(seed);
        for(int t=1;t<=119;t++){
            if(t==101){
                site.setBlock(Vars.content.block(216),team,0);
                Vars.indexer.addIndex(site);
                site.build.health=40f;
                Vars.indexer.notifyHealthChanged(site.build);
            }
            Time.delta=1;
            Time.update();
            Time.time=t;
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            u.update();
            if (u.isShooting != in.readBoolean())
                throw new AssertionError("Repair trigger kind="+kind+" team="+owner+" seed="+seed+" t="+t);
            if (u.isShooting && first==0) first=t;
        }
        u.remove();site.build.remove();
        for(var bullet:Groups.bullet)bullet.hit=true;
        Groups.bullet.clear();
        return first;
    }

    static void clock(Path dir) throws IOException {
        int observations = 0;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("repair-clock.bin"))))) {
            for (int kind : new int[]{21,22}) for (int team : new int[]{1,5}) {
                for (int seed : new int[]{1111,1,2,3,5,6,7,21,244}) {
                    int at = first(in,kind,team,seed);
                    if (at < 101 || at > 115) throw new AssertionError("First scan " + at);
                    observations += 119;
                }
            }
            if (in.read() != -1 || observations != 4284) throw new AssertionError("Repair clock length");
        }
        System.out.println("Repair clock samples=" + observations);
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(112,112);
        Vars.collisions=new EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-250,-250,1500,1500);
        clock(Path.of(args[0]));
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"repair-orders.bin"))))){
            for(int kind=21;kind<=23;kind++)for(int mode=0;mode<5;mode++)run(in,kind,mode);
            if(in.read()!=-1)throw new AssertionError("trailing repair orders");
        }
        CheckPlasmaOrders.run(args[0]);
        System.out.println("OK repairs build="+Version.buildString()+" ticks="+ticks+" triggers="+triggers+" launches="+launches);
    }
}
