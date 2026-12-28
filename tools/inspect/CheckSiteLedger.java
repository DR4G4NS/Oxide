import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.content.Items;
import mindustry.game.Team;
import mindustry.gen.Unit;
import mindustry.world.blocks.ConstructBlock;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Check material debits and refunds on the same tile through four direction changes. */
final class CheckSiteLedger {
    static int errors, steps;
    static String label;

    static void check(String name,float rust,float expected){
        if(rust!=expected && ++errors<=8)
            System.err.println("Site "+label+" "+name+" Rust="+rust+" JAR="+expected);
    }

    static void compare(Path dir,Unit builder,CoreBuild core)throws Exception{
        arc.Core.app=new arc.mock.MockApplication();
        arc.Core.audio=new arc.mock.MockAudio();
        Vars.fogControl=new mindustry.game.FogControl();
        var fraction=CheckBuilderOrders.field("accumulator");
        var total=CheckBuilderOrders.field("totalAccumulator");
        var left=CheckBuilderOrders.field("itemsLeft");
        var site=Vars.world.tile(44,104);
        var wall=Blocks.plastaniumWallLarge;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("site-ledgers.bin"))))){
            for(String worker:new String[]{"pilot","unit"})for(int start=0;start<3;start++)for(int extra:new int[]{-40,0,17}){
                int cap=in.readInt();
                site.setAir();
                site.setBlock(ConstructBlock.get(wall.size),Team.sharded,0);
                var b=(ConstructBuild)site.build;
                if(start==0)b.setDeconstruct(wall);else b.setConstruct(Blocks.air,wall);
                float speed=builder.type.buildSpeed/b.buildCost;
                core.storageCapacity=cap;
                for(var row:wall.requirements)core.items.set(row.item,100);
                if(start!=0)for(int i=0;i<240;i++)b.construct(builder,core,speed,null);
                if(start==2){
                    var bytes=new ByteArrayOutputStream();
                    b.write(Writes.get(new DataOutputStream(bytes)));
                    site.setAir();
                    site.setBlock(ConstructBlock.get(wall.size),Team.sharded,0);
                    b=(ConstructBuild)site.build;
                    var saved=new DataInputStream(new ByteArrayInputStream(bytes.toByteArray()));
                    b.read(Reads.get(saved),b.version());
                    if(saved.available()!=0)throw new AssertionError("unread construction ledger");
                }
                for(var row:wall.requirements)core.items.set(row.item,cap+extra);
                for(int tick=1;tick<=288;tick++){
                    label=worker+" start="+start+" extra="+extra+" tick="+tick;
                    if(tick<=117 || tick>190 && tick<=231)b.deconstruct(builder,core,speed);
                    else b.construct(builder,core,speed,null);
                    check("progress",in.readFloat(),b.progress);
                    for(int i=0;i<wall.requirements.length;i++){
                        var item=wall.requirements[i].item;
                        check("stock "+item,in.readInt(),core.items.get(item));
                        check("fraction "+item,in.readFloat(),((float[])fraction.get(b))[i]);
                        check("accrued "+item,in.readFloat(),((float[])total.get(b))[i]);
                        check("remaining "+item,in.readInt(),((int[])left.get(b))[i]);
                    }
                    steps++;
                }
            }
            if(in.read()!=-1 || steps!=5184 || errors!=0)
                throw new AssertionError("site ledger errors="+errors+" steps="+steps);
        }
        site.setAir();
        // A stalled turn, work and reversal followed by a single update
        // large enough to overtake the unpaid balance of each material.
        site.setBlock(ConstructBlock.get(wall.size),Team.sharded,0);
        var resumed=(ConstructBuild)site.build;
        resumed.setConstruct(Blocks.air,wall);
        float rate=builder.type.buildSpeed/resumed.buildCost;
        core.items.set(Items.metaglass,100);
        core.items.set(Items.plastanium,0);
        resumed.construct(builder,core,rate*500,null);
        core.items.set(Items.plastanium,100);
        resumed.construct(builder,core,rate*240,null);
        resumed.deconstruct(builder,core,rate*100);
        resumed.construct(builder,core,rate*500,null);
        if(site.block()!=wall)throw new AssertionError("unfinished reversal");
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("site-finish.bin")))){
            CheckPartialBuild.inventory(core,in.readInt(),in.readInt());
            if(in.read()!=-1)throw new AssertionError("trailing final debit");
        }
        site.setAir();
        System.out.println("Construction ledger cases=18 steps="+steps+" finish="+
            core.items.get(Items.metaglass)+"/"+core.items.get(Items.plastanium));
    }
}
