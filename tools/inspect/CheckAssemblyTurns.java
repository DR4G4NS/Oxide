import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.logic.*;
import arc.math.Mathf;
import mindustry.world.blocks.units.UnitAssembler.UnitAssemblerBuild;
import mindustry.world.blocks.units.UnitAssemblerModule.UnitAssemblerModuleBuild;
import mindustry.world.blocks.payloads.BuildPayload;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;

/** Compare the final wall delivered directly and through an assembly module. */
public final class CheckAssemblyTurns {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int trial,tick,frames,active,waiting,stocked,working;

    static void check(DataInputStream in,String name,float actual) throws IOException {
        float rust=in.readFloat();
        if (Float.floatToIntBits(rust)!=Float.floatToIntBits(actual) && errors.merge(name,1,Integer::sum)<=2)
            System.err.println("trial="+trial+" tick="+tick+" "+name+" Rust="+rust+" JAR="+actual);
    }

    static void replay(String program,DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=false;
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32);
        for(int y=0;y<32;y++)for(int x=0;x<32;x++)
            Vars.world.tiles.set(x,y,new mindustry.world.Tile(x,y,33,0,0));
        Vars.emptyTile=Vars.world.tile(0,0);
        Vars.state.rules.unitCap=50;
        Vars.state.rules.unitCapVariable=false;
        int id=in.readShort(),tier=in.readUnsignedByte();
        int[] types={id,tier==1?396:346,443};
        int[] places={6<<16|15,24<<16|15,15<<16|28};
        var sites=new Building[3];
        for(int count=0;count<3;count++){
            int i=in.readUnsignedByte();
            var tile=Vars.world.tile(places[i]);
            tile.setBlock(Vars.content.block(types[i]),Team.sharded,types[i]==396?2:0);
            sites[i]=tile.build;
            tile.build.placed();
        }
        Vars.world.setGenerating(false);
        for(var b:sites)b.updateProximity();
        Groups.resize(-48,-48,352,352);
        var plant=(UnitAssemblerBuild)sites[0];
        if(tier==1){
            var module=(UnitAssemblerModuleBuild)sites[1];
            Vars.indexer.addIndex(plant.tile);
            module.findLink();
            if(module.link!=plant)throw new AssertionError("disconnected module");
        }
        if(plant.currentTier!=tier)throw new AssertionError("module");
        var logic=(LogicBuild)sites[2];
        logic.updateCode(program);
        if(logic.executor.instructions.length!=9)throw new AssertionError("processor");
        var gas=Vars.content.liquid(10);
        plant.liquids.set(gas,40);
        var needs=plant.plan().requirements;
        var wall=(mindustry.world.Block)needs.get(1).item;
        plant.blocks.add(needs.get(0).item,needs.get(0).amount);
        plant.blocks.add(wall,needs.get(1).amount-1);
        var center=plant.getUnitSpawn().cpy();
        for(int i=0;i<4;i++){
            var drone=Vars.content.unit(63).create(Team.sharded);
            drone.set(center.x+(i==1||i==2?-52:52),center.y+(i>=2?-52:52));
            drone.rotation=225+90*i;
            ((BuildingTetherc)drone).building(plant);
            drone.add();
            plant.units.add(drone);
        }
        Time.time=240;
        Time.setInternalTime(240);
        for(tick=0;tick<144;tick++){
            Time.delta=in.readFloat();
            Time.update();
            Vars.state.tick=Time.time;
            Vars.state.updateId++;
            for(int i=0;i<=tier;i++){
                sites[i].power.status=in.readFloat();
                sites[i].enabled=in.readBoolean();
                if(tick==45)sites[i].applySlowdown(0.625f,19f);
            }
            if(tick==17){
                var part=new BuildPayload(wall,Team.sharded);
                if(tier==0)plant.payload=part;
                else ((UnitAssemblerModuleBuild)sites[1]).payload=part;
            }
            Mathf.rand.setSeed(9854+tick);
            Groups.build.update();
            for(var name:new String[]{"made","running","coolant","stock","waiting","active"}){
                float value=(float)logic.executor.optionalVar(name).num();
                check(in,name,value);
                if(value>0&&name.equals("running"))active++;
                if(value>0&&name.equals("waiting"))waiting++;
            }
            check(in,"efficiency",plant.efficiency);
            check(in,"progress",plant.progress);
            check(in,"cyanogen",plant.liquids.get(gas));
            if(in.readBoolean()!=plant.shouldConsumePower)errors.merge("admission",1,Integer::sum);
            if(in.readInt()!=plant.blocks.get(wall))errors.merge("wall",1,Integer::sum);
            if(plant.blocks.get(wall)==needs.get(1).amount)stocked++;
            if(plant.progress>0)working++;
            check(in,"random",Mathf.rand.nextFloat());
            frames++;
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckPathfinder.init(32,32);
        Vars.collisions=new mindustry.entities.EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.graphics=new arc.mock.MockGraphics();
        Core.camera=new arc.graphics.Camera();
        Core.files=new arc.mock.MockFiles();
        Vars.fogControl=new FogControl();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"assembly-turns.bin"))))) {
            String program=in.readUTF();
            for (trial=0;trial<36;trial++) replay(program,in);
            if (in.read()!=-1) throw new AssertionError("unexpected trailing data");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK assembly turns build="+Version.buildString()+" cases="+trial+" steps="+frames+
            " active="+active+" waiting="+waiting+" stocked="+stocked+" working="+working);
    }
}
