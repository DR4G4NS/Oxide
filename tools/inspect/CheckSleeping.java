import arc.math.Mathf;
import arc.math.Rand;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;
import mindustry.world.blocks.distribution.Conveyor;

/** Keep four guns firing while transports leave and rejoin Groups.build.
 * Verify the identity of each slot before comparing the new launches. */
public final class CheckSleeping {
    static int trial,tick,checks,slept,woke,shots,together;

    static void same(String key,float expected,float actual){
        if(Float.floatToIntBits(expected)!=Float.floatToIntBits(actual))
            throw new AssertionError("case="+trial+" tick="+tick+" "+key+" Rust="+expected+" JAR="+actual);
    }
    static void input(Building b,int event){
        switch(event){
            case 1 -> {
                if(b.block instanceof Conveyor){
                    b.handleStack(Items.copper,1,null);
                    b.removeStack(Items.copper,1);
                }else{
                    if(!b.acceptLiquid(b,Liquids.water))throw new AssertionError("liquid refused");
                    b.handleLiquid(b,Liquids.water,1);
                    b.liquids.clear();
                }
            }
            case 2 -> Vars.world.tile(b.pos()+1).setBlock(Blocks.copperWall,b.team,0);
            case 3 -> Vars.world.tile(b.pos()+1).setAir();
        }
    }
    static void run(DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        Vars.indexer=new BlockIndexer();
        Vars.state=new GameState();
        Vars.world.setGenerating(true);
        Vars.world.resize(40,40).fill();
        Building[] sites=new Building[12];
        boolean[] active=new boolean[sites.length];
        for(int i=0;i<sites.length;i++){
            var cell=Vars.world.tile(in.readInt());
            cell.setBlock(Vars.content.block(in.readShort()),Team.sharded,0);
            sites[i]=cell.build;
            sites[i].placed();
            sites[i].health=320;
            active[i]=true;
        }
        Vars.world.setGenerating(false);
        for(var site:sites)site.updateProximity();
        Time.time=240;
        Time.setInternalTime(240);
        Mathf.rand.setSeed(123456);
        for(tick=0;tick<780;tick++){
            Time.delta=in.readFloat();
            Time.update();
            for(var site:sites){
                if(site instanceof TurretBuild gun){
                    while(gun.acceptItem(gun,Items.copper))gun.handleItem(gun,Items.copper);
                    gun.targetPos.set(163,160);
                    gun.logicShooting=true;
                    gun.logicControlTime=120;
                }else{
                    boolean enabled=in.readBoolean();
                    input(site,in.readUnsignedByte());
                    site.enabled=enabled;
                }
            }
            Groups.build.update();
            for(int i=0;i<sites.length;i++){
                var b=sites[i];
                int slot=Groups.build.rawSeq().indexOf(b,true);
                same(i+" "+b.block.name,in.readInt(),slot);
                if(active[i] && slot==-1)slept++;
                if(!active[i] && slot!=-1)woke++;
                active[i]=slot!=-1;
                checks++;
            }
            int count=Groups.bullet.size();
            same("shots",in.readInt(),count);
            if(count>1)together++;
            shots+=count;
            for(var b:Groups.bullet){
                same("x",in.readFloat(),b.x);
                same("y",in.readFloat(),b.y);
                same("vx",in.readFloat(),b.vel.x);
                same("vy",in.readFloat(),b.vel.y);
            }
            if(in.readLong()!=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong())
                throw new AssertionError("random case="+trial+" tick="+tick);
            Groups.isClearing=true;
            Groups.bullet.clear();
            Groups.isClearing=false;
        }
    }
    public static void main(String[] args) throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"sleeping.bin"))))){
            for(trial=0;trial<6;trial++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing slots");
        }
        System.out.println("OK sleeping build="+Version.buildString()+" checks="+checks+
            " slept="+slept+" woke="+woke+" shots="+shots+" simultaneous="+together);
    }
}
