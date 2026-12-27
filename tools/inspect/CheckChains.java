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
import mindustry.world.blocks.distribution.Conveyor.ConveyorBuild;
import mindustry.world.blocks.distribution.Junction.JunctionBuild;
import mindustry.world.blocks.storage.Unloader.UnloaderBuild;

/** Track four conveyor chains as their guns acquire and spend ammunition. */
public final class CheckChains {
    static int trial,tick,checks,slept,woke,shots,together,deposits,items,blocked,unloaded;

    static void same(String key,float expected,float actual){
        if(Float.floatToIntBits(expected)!=Float.floatToIntBits(actual))
            throw new AssertionError("case="+trial+" tick="+tick+" "+key+" Rust="+expected+" JAR="+actual);
    }
    static void run(DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        Vars.indexer=new BlockIndexer();
        Vars.state=new GameState();
        Vars.world.setGenerating(true);
        Vars.world.resize(40,40).fill();
        Building[] sites=new Building[24];
        boolean[] active=new boolean[sites.length];
        for(int i=0;i<sites.length;i++){
            var cell=Vars.world.tile(in.readInt());
            cell.setBlock(Vars.content.block(in.readShort()),Team.sharded,in.readUnsignedByte());
            sites[i]=cell.build;
            sites[i].placed();
            if(trial>=6)sites[i].updateProximity();
            if(sites[i].block == Blocks.container)sites[i].items.set(Items.copper,120);
            sites[i].health=320;
            active[i]=sites[i].block.update;
        }
        Vars.world.setGenerating(false);
        if(trial<6){
            for(var site:sites)site.updateProximity();
        }else{
            // Routers see two neighbors in placement order, independent
            // of the identity hash assigned by a particular JVM.
            var order=java.util.Arrays.asList(sites);
            for(var site:sites)if(site.block==Blocks.router){
                if(site.proximity.size!=2 || order.indexOf(site.proximity.first())>=order.indexOf(site.proximity.peek()))
                    throw new AssertionError("out of order ports: "+site);
            }
        }
        Time.time=240;
        Time.setInternalTime(240);
        Mathf.rand.setSeed(123456);
        for(tick=0;tick<1080;tick++){
            Time.delta=in.readFloat();
            Time.update();
            for(var site:sites){
                if(site instanceof TurretBuild gun){
                    gun.targetPos.set(163,160);
                    gun.logicShooting=true;
                    gun.logicControlTime=120;
                }else if(site instanceof ConveyorBuild){
                    site.enabled=in.readBoolean();
                    if(in.readBoolean()){
                        boolean accepted=site.acceptStack(Items.copper,1,null)==1;
                        if(accepted!=in.readBoolean())throw new AssertionError("feed case="+trial+" tick="+tick+" "+site);
                        if(accepted){
                            site.handleStack(Items.copper,1,null);
                            deposits++;
                        }
                    }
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
                if(b instanceof TurretBuild gun){
                    same(i+" ammo",in.readFloat(),gun.totalAmmo);
                }else if(b instanceof UnloaderBuild u){
                    same(i+" timer",in.readFloat(),u.unloadTimer);
                }else if(b instanceof JunctionBuild j){
                    int queued=0;
                    for(int n:j.buffer.indexes)queued+=n;
                    same(i+" queued",in.readInt(),queued);
                }else if(b.block==Blocks.container || b.block==Blocks.router){
                    same(i+" "+b.block.name,in.readInt(),b.items.get(Items.copper));
                    if(tick==1079 && b.block==Blocks.container)unloaded+=120-b.items.get(Items.copper);
                }else{
                    var belt=(ConveyorBuild)b;
                    same(i+" min",in.readFloat(),belt.minitem);
                    same(i+" heat",in.readFloat(),belt.clogHeat);
                    same(i+" len",in.readUnsignedByte(),belt.len);
                    same(i+" inventory",belt.len,belt.items.get(Items.copper));
                    for(int n=0;n<belt.len;n++){
                        same(i+" y"+n,in.readFloat(),belt.ys[n]);
                        items++;
                    }
                    if(belt.clogHeat>0.5f)blocked++;
                }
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
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"chains-"+Version.buildString()+".bin"))))){
            for(trial=0;trial<12;trial++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing slots");
        }
        System.out.println("OK chains build="+Version.buildString()+" checks="+checks+
            " input="+deposits+" positions="+items+" stalled="+blocked+" slept="+slept+" woke="+woke+" shots="+shots+" simultaneous="+together+" unloaded="+unloaded);
    }
}
