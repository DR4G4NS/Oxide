import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Items;
import mindustry.core.*;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.distribution.Conveyor.ConveyorBuild;

/** Follow natural acceleration on a line, then place the same unit on
 * a congested belt and let the queue clear. Keep AI steering off. */
public final class CheckBeltMotion {
    static int tick,trial,moving,blocked,dormant,failed;
    static String label;
    static final Set<String> seen=new HashSet<>();

    static void check(String key,float rust,float actual) {
        if(Float.floatToIntBits(rust)!=Float.floatToIntBits(actual)){
            failed++;
            if(seen.add(label+"/"+key) && seen.size()<48)
                System.err.println(label+" tick="+tick+" "+key+" Rust="+rust+" JAR="+actual);
        }
    }
    static void run(DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=false;
        for(int x=0;x<40;x++)for(int y=0;y<40;y++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var block=Vars.content.block(in.readShort());
        int dir=in.readUnsignedByte();
        var kind=Vars.content.unit(in.readShort());
        label=block.name+"/"+dir+"/"+kind.name;
        var sites=new ConveyorBuild[10];
        for(int i=0;i<sites.length;i++){
            var t=Vars.world.tile(in.readInt());
            t.setBlock(block,Team.sharded,dir);
            sites[i]=(ConveyorBuild)t.build;
        }
        for(var b:sites)b.updateProximity();
        var u=kind.create(Team.crux);
        u.controller(new AIController(){@Override public void updateUnit(){}});
        float ox=in.readFloat(),oy=in.readFloat();
        u.set(160+ox,160+oy);
        u.add();
        u.updateLastPosition();
        Time.time=240;
        Time.setInternalTime(240);
        var load=sites[9];
        for(tick=0;tick<420;tick++){
            Time.delta=in.readFloat();
            Time.update();
            if(tick==210||tick==290){
                u.set(40+ox,40+oy);
                u.vel.setZero();
            }
            if(tick==210)load.handleStack(Items.copper,3,null);
            if(tick==286)load.removeStack(Items.copper,2);
            for(var b:sites){
                b.enabled=tick<94||tick>=125;
                if(tick>=41&&tick<80)b.applyBoost(1.5f,Time.delta+0.001f);
                else b.applySlowdown(1f,0);
            }
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            u.update();
            Groups.build.update();
            check("x",in.readFloat(),u.x);
            check("y",in.readFloat(),u.y);
            check("vx",in.readFloat(),u.vel.x);
            check("vy",in.readFloat(),u.vel.y);
            check("clogHeat",in.readFloat(),load.clogHeat);
            if(u.vel.x!=0||u.vel.y!=0)moving++;
            if(load.clogHeat>0.5f)blocked++;
            for(var b:sites){
                int i=Groups.build.rawSeq().indexOf(b,true);
                check("slot",in.readInt(),i);
                if(i<0)dormant++;
            }
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Vars.world.resize(40,40).fill();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-48,-48,416,416);
        var path=Path.of(args[0],"belt-motion-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            for(trial=0;trial<72;trial++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing belt samples");
        }
        if(failed!=0)throw new AssertionError("belt motion differences "+failed);
        System.out.println("OK belt motion build="+Version.buildString()+" cases="+trial+
            " ticks="+trial*420+" moving="+moving+" blocked="+blocked+" dormant="+dormant);
    }
}
