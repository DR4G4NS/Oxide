import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.logic.*;
import mindustry.logic.LExecutor.SetPropI;
import mindustry.world.Block;
import mindustry.world.blocks.defense.ForceProjector.ForceBuild;
import mindustry.world.blocks.defense.turrets.ItemTurret.ItemTurretBuild;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;
import mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild;

/** Run the real SetPropI, reading the resulting ItemModule, LiquidModule,
 * battery charge and projector shield after every instruction. */
public final class CheckProperties {
    static final Map<String,String> errors=new TreeMap<>();
    static final LVar type=new LVar("property"),of=new LVar("target"),value=new LVar("value");
    static final SetPropI instr=new SetPropI(type,of,value);
    static int stacks,fluids,energy,shields,enabled;
    static String scenario;
    static Building create(Block block){
        var b=block.newBuilding().create(block,Team.sharded);
        b.tile=Vars.world.tile(16,16);
        b.tile.build=b;
        b.set(128+block.offset,128+block.offset);
        if(b instanceof CoreBuild core)core.storageCapacity=block.itemCapacity;
        if(b instanceof UnitFactoryBuild f)f.created();
        of.setobj(b);
        return b;
    }
    static void set(Object what,double amount){
        type.setobj(what);
        value.setnum(amount);
        instr.run(null);
        scenario=what+" to "+amount;
    }
    static void same(Block block,String name,double rust,double java){
        if(rust!=java)errors.putIfAbsent(block+" "+name,scenario+" Rust="+rust+" JAR="+java);
    }
    static void compare(DataInputStream in,Block block)throws IOException{
        if(in.readShort()!=block.id)throw new AssertionError("block order "+block);
        var p=create(block);
        set(LAccess.enabled,0);
        same(block,"enabled",in.readBoolean()?1:0,p.enabled?1:0);
        enabled++;
        for(double amount:new double[]{-2,3.625,100000000}){
            set(LAccess.totalPower,amount);
            same(block,"power",in.readFloat(),p.sense(LAccess.totalPower));
            energy++;
        }
        if(p instanceof ForceBuild shield){
            shield.phaseHeat=0.375f;
            for(double amount:new double[]{-25,0,4.5,50000}){
                set(LAccess.shield,amount);
                same(block,"buildup",in.readFloat(),shield.buildup);
                same(block,"shield",in.readFloat(),p.sense(LAccess.shield));
                shields++;
            }
        }
        for(var item:Vars.content.items()){
            var b=create(block);
            for(double amount:new double[]{3.9,20000,-1,2,0,1}){
                set(item,amount);
                same(block,"stored",in.readInt(),b.items==null?0:b.items.get(item));
                same(block,"total",in.readInt(),b.items==null?0:b.items.total());
                same(block,"ammo",in.readFloat(),b instanceof ItemTurretBuild t?t.totalAmmo:0);
                stacks++;
            }
        }
        for(var liquid:Vars.content.liquids()){
            var b=create(block);
            var next=Vars.content.liquid((liquid.id+1)%Vars.content.liquids().size);
            int step=0;
            for(double amount:new double[]{3.625,20000,2,0.09375,1.25,-1,0}){
                set(step==2||step==4||step==6?next:liquid,amount);
                same(block,"stored liquid",in.readFloat(),b.liquids==null?0:b.liquids.get(liquid));
                same(block,"second liquid",in.readFloat(),b.liquids==null?0:b.liquids.get(next));
                same(block,"current liquid",in.readFloat(),b.liquids==null?0:b.liquids.currentAmount());
                fluids++;
                step++;
            }
        }
    }
    static int shared;
    static void shared(DataInputStream in)throws Exception{
        for(int team:new int[]{1,2,0})for(int id=339;id<=344;id++)for(int store=345;store<=348;store++){
            for(boolean burn:new boolean[]{false,true}){
                var t=Team.get(team);
                var coreBlock=Vars.content.block(id);
                var storage=(mindustry.world.blocks.storage.StorageBlock)Vars.content.block(store);
                if(in.readUnsignedByte()!=team || in.readShort()!=id || in.readShort()!=store || in.readBoolean()!=burn)
                    throw new AssertionError("shared inventory order");
                var deltas=new CheckCampaign.Deltas(mindustry.content.Planets.serpulo.sectors.get(170));
                Vars.state.rules.coreIncinerates=burn;
                Vars.state.rules.onlyDepositCore=true;
                var core=(CoreBuild)coreBlock.newBuilding().create(coreBlock,t);
                var neighbor=(mindustry.world.blocks.storage.StorageBlock.StorageBuild)storage.newBuilding().create(storage,t);
                core.storageCapacity=coreBlock.itemCapacity;
                if(storage.coreMerge){
                    neighbor.linkedCore=core;
                    neighbor.items=core.items;
                    core.storageCapacity+=storage.itemCapacity;
                }
                for(var item:Vars.content.items()){
                    int n=0;
                    for(int amount:new int[]{30,30000,31000,7,-1,0,0}){
                        of.setobj(n==1||n==3||n==6?neighbor:core);
                        set(item,amount);
                        same(coreBlock,"core via "+storage,in.readInt(),core.items.get(item));
                        same(storage,"storage via "+coreBlock,in.readInt(),neighbor.items.get(item));
                        n++;
                        same(coreBlock,"campaign via "+storage,in.readInt(),deltas.core(item));
                        shared++;
                    }
                }
            }
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var input=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"properties.bin"))))){
            for(Block block:Vars.content.blocks())if(block.hasBuilding())compare(input,block);
            if(input.read()!=-1)throw new AssertionError("trailing property bytes");
        }
        try(var input=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"shared-properties.bin"))))){
            shared(input);
            if(input.read()!=-1)throw new AssertionError("trailing shared item bytes");
        }
        if(!errors.isEmpty()){
            errors.forEach((k,v)->System.err.println(k+" "+v));
            throw new AssertionError("mismatched properties="+errors.size());
        }
        System.out.println("OK properties build="+Version.buildString()+" stacks="+stacks+" fluids="+fluids+
            " energy="+energy+" shields="+shields+" enabled="+enabled+" shared="+shared+" sectorDeltas="+shared);
    }
}
