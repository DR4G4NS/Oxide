import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.world.blocks.defense.turrets.*;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;
import mindustry.world.blocks.defense.turrets.ContinuousTurret.ContinuousTurretBuild;
import mindustry.world.blocks.defense.turrets.ItemTurret.ItemEntry;

/** Run item deliveries on the actual turret, compare stacks, then reload saves and sync. */
public final class CheckTurretStacks {
    static int block,tick,steps,frames;
    static DataInputStream in;
    static void equal(String what,float expected,float actual){
        if(actual!=expected)throw new AssertionError(block+" tick="+tick+" "+what+" expected="+expected+" actual="+actual);
    }
    static void flag(String what,boolean actual) throws Exception{
        boolean value=in.readBoolean();
        if(actual!=value)throw new AssertionError(block+" tick="+tick+" "+what+" expected="+value+" actual="+actual);
    }
    static TurretBuild create(int x){
        var tile=Vars.world.tile(x,16);
        tile.setBlock(Vars.content.block(block),Team.sharded,0);
        var t=(TurretBuild)tile.build;
        t.efficiency=t.potentialEfficiency=1;
        return t;
    }
    static void load(TurretBuild t,boolean save) throws Exception{
        var source=new DataInputStream(new ByteArrayInputStream(in.readNBytes(in.readInt())));
        float rotation=t.rotation,reload=t.reloadCounter;
        if(save){
            equal("chunk length",source.readInt(),source.available());
            byte rev=source.readByte();
            equal("revision",t.version(),rev);
            t.readAll(Reads.get(source),rev);
            equal("saved rotation",236.25f,t.rotation);
            equal("saved reload",((Turret)t.block).reload*0.35f,t.reloadCounter);
        }else{
            t.readSync(Reads.get(source),t.version());
            equal("local rotation",rotation,t.rotation);
            equal("local reload",reload,t.reloadCounter);
        }
        if(t instanceof ContinuousTurretBuild ct)equal("length",61.5f,ct.lastLength);
        equal("extra bytes",0,source.available());
        frames++;
    }
    static void check(TurretBuild a,TurretBuild b){
        equal("total",a.totalAmmo,b.totalAmmo);
        equal("count",a.ammo.size,b.ammo.size);
        for(int n=0;n<a.ammo.size;n++){
            equal("item",a.ammo.get(n).type().id,b.ammo.get(n).type().id);
            equal("rounds",a.ammo.get(n).amount,b.ammo.get(n).amount);
        }
    }
    public static void main(String[] args) throws Exception{
        Version.init();
        CheckTerrain.init();
        int blocks=0;
        try(var input=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"magazines.bin"))))){
            in=input;
            for(var b:Vars.content.blocks()){
                if(!(b instanceof Turret))continue;
                block=in.readShort();
                equal("block",b.id,block);
                var t=create(7);
                for(var prev:Vars.content.liquids()){
                    for(float level:new float[]{0f,0.5f,1.001f,2.501f,8f}){
                        if(t.liquids!=null)t.liquids.reset(prev,level);
                        for(var liquid:Vars.content.liquids()){
                            flag("accept "+prev+" "+level+" -> "+liquid,t.acceptLiquid(t,liquid));
                        }
                    }
                }
                if(t.liquids!=null)t.liquids.reset(Vars.content.liquid(0),0f);
                if(b instanceof ItemTurret){
                    for(tick=1;tick<=480;tick++){
                        var item=Vars.content.item(in.readShort());
                        boolean ok=t.acceptItem(t,item);
                        flag("accept",ok);
                        if(ok)t.handleItem(t,item);
                        boolean available=t.hasAmmo();
                        flag("ready",available);
                        if(tick%3!=0&&available)equal("bullet",in.readShort(),t.useAmmo().id);
                        equal("total",in.readShort(),t.totalAmmo);
                        equal("count",in.readUnsignedByte(),t.ammo.size);
                        for(var entry:t.ammo){
                            equal("item",in.readShort(),((ItemEntry)entry).item.id);
                            equal("rounds",in.readShort(),entry.amount);
                        }
                        if(tick==360){
                            load(t,false);
                            t.potentialEfficiency=1;
                        }
                        steps++;
                    }
                }
                var client=create(16);
                var save=create(25);
                load(client,false);
                load(save,true);
                check(t,client);check(t,save);
                for(var obj:new TurretBuild[]{t,client,save})obj.tile.setAir();
                blocks++;
            }
            equal("trailing data",-1,in.read());
        }
        System.out.println("OK turret stacks build="+Version.buildString()+" blocks="+blocks+" ticks="+steps+" frames="+frames);
    }
}
