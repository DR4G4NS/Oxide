import arc.Core;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.game.Team;
import mindustry.gen.Unit;
import mindustry.logic.GlobalVars;
import mindustry.world.blocks.ConstructBlock;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** The same program runs before and after the construction site's own update. */
final class CheckSiteSensors {
    static LogicBuild processor(int x,String code){
        var tile=Vars.world.tile(x,104);
        tile.setBlock(Blocks.worldProcessor,Team.sharded,0);
        var build=(LogicBuild)tile.build;
        build.updateCode(code);
        if(build.executor.instructions.length!=5)throw new AssertionError("invalid sensor program");
        return build;
    }

    static void compare(Path dir,Unit worker)throws IOException{
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        var base=Vars.world.tile(62,104);
        base.setBlock(Blocks.coreShard,Team.sharded,0);
        var core=(CoreBuild)base.build;
        core.storageCapacity=4000;
        core.items.set(Items.metaglass,100);
        core.items.set(Items.plastanium,100);
        var tile=Vars.world.tile(44,104);
        var wall=Blocks.plastaniumWallLarge;
        tile.setAir();
        int errors=0,seen=0;
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("site-motion.bin")))){
            String code=in.readUTF();
            var early=processor(39,code);
            tile.setBlock(ConstructBlock.get(wall.size),Team.sharded,0);
            var site=(ConstructBuild)tile.build;
            site.setDeconstruct(wall);
            var late=processor(49,code);
            float rate=worker.type.buildSpeed/site.buildCost;
            for(int tick=0;tick<=96;tick++){
                switch(tick%8){
                    case 0,1,2,6 -> site.deconstruct(worker,core,rate);
                    case 3,4 -> site.construct(worker,core,rate,null);
                }
                for(var build:new LogicBuild[]{early,late}){
                    if(build==late)site.updateTile();
                    build.updateConsumption();
                    build.updateTile();
                    if(tick==0)continue;
                    int breaking=build.executor.optionalVar("demolishing").numi();
                    float progress=build.executor.optionalVar("fraction").numf();
                    var output=build.executor.optionalVar("output").obj();
                    int rust=in.readInt();
                    float fraction=in.readFloat();
                    if((rust!=breaking || fraction!=progress || output!=wall) && ++errors<=5)
                        System.err.println("sensor tick="+tick+" early="+(build==early)+" JAR="+breaking+"/"+progress+"/"+output+" Rust="+rust+"/"+fraction);
                    seen+=breaking;
                }
            }
            if(in.read()!=-1 || errors!=0 || seen!=48)throw new AssertionError("construction sensors errors="+errors+" seen="+seen);
        }
        System.out.println("Site sensors updates=96 observations=192 demolishing="+seen);
    }
}
