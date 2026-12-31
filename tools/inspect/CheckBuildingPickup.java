import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Block;
import mindustry.world.blocks.payloads.*;
import mindustry.world.blocks.distribution.ItemBridge.ItemBridgeBuild;
import mindustry.world.blocks.production.AttributeCrafter.AttributeCrafterBuild;
import mindustry.world.blocks.defense.ForceProjector.ForceBuild;
import mindustry.world.meta.BuildVisibility;

/** Whole-building pickup by a player or logic. After admission deserialize
 * the exact nested bytes and make sure the following field is untouched. */
public final class CheckBuildingPickup {
    static int blocks,attempts,accepted,bodies;
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static void fail(Block b,String key,String detail){
        String label=b+" "+key;
        if(!errors.containsKey(label) && errors.size()<25)
            System.err.println(label+" "+detail);
        errors.merge(label,1,Integer::sum);
    }
    static void prepare(Building b){
        if(b.power!=null && b.block.consPower!=null){
            b.power.status=b.block.consPower.buffered ? 0.625f : 0.75f;
        }
        if(b instanceof ItemBridgeBuild bridge)bridge.link=arc.math.geom.Point2.pack(42,40);
        if(b instanceof AttributeCrafterBuild craft){
            craft.progress=0.25f;
            craft.warmup=0.8f;
        }
        if(b instanceof ForceBuild shield){
            shield.buildup=32f;
            shield.radscl=0.4f;
            shield.warmup=0.8f;
            shield.phaseHeat=0.5f;
        }
    }
    static void compare(Building expected,Building read){
        var block=expected.block;
        if(expected.power!=null && block.consPower!=null && read.power.status!=expected.power.status){
            fail(block,"power",read.power.status+" vs "+expected.power.status);
        }
        if(expected instanceof ItemBridgeBuild bridge && bridge.link!=((ItemBridgeBuild)read).link){
            fail(block,"link","bridge still connected");
        }
        if(expected instanceof AttributeCrafterBuild craft){
            var result=(AttributeCrafterBuild)read;
            if(craft.progress!=result.progress || craft.warmup!=result.warmup)
                fail(block,"craft",result.progress+" warmup="+result.warmup);
        }
        if(expected instanceof ForceBuild shield){
            var result=(ForceBuild)read;
            if(shield.buildup!=result.buildup || shield.radscl!=result.radscl ||
                    shield.warmup!=result.warmup || shield.phaseHeat!=result.phaseHeat)
                fail(block,"projector","buildup="+result.buildup+" radius="+result.radscl+
                    " warmup="+result.warmup+" phase="+result.phaseHeat);
        }
    }
    static void body(Building expected,byte[] payload)throws Exception{
        Block block=expected.block;
        expected.pickedUp();
        expected.afterPickedUp();
        var bytes=new ByteArrayOutputStream();
        bytes.write(payload);
        new DataOutputStream(bytes).writeInt(0x370f823f);
        var raw=new DataInputStream(new ByteArrayInputStream(bytes.toByteArray()));
        try{
            if(!(Payload.read(Reads.get(raw)) instanceof BuildPayload b)
                    || b.block()!=block || b.build.health!=block.health || b.build.team!=Team.sharded
                    || raw.readInt()!=0x370f823f || raw.available()!=0){
                fail(block,"decoded","length="+payload.length+" remaining="+raw.available());
            }else{
                compare(expected,b.build);
                bodies++;
            }
        }catch(Exception ex){
            fail(block,"payload",ex.toString());
        }
    }
    static void verify(DataInputStream in,Block block)throws Exception{
        if(in.readShort()!=block.id)throw new AssertionError("missing "+block);
        blocks++;
        for(int kind:new int[]{22,23,24,52,54,58,59,60}){
            var unit=Vars.content.unit(kind).create(Team.sharded);
            var carrier=(Payloadc)unit;
            for(int mode=0;mode<7;mode++){
                var team=mode==4?Team.crux:mode==5?Team.derelict:Team.sharded;
                var b=block.newBuilding().create(block,team);
                b.tile=Vars.world.tile(40,40);
                prepare(b);
                b.set(320+block.offset,320+block.offset);
                unit.set(mode==6?560:320,320);
                carrier.payloads().clear();
                if(mode==2 || mode==3)carrier.addPayload(new BuildPayload(Blocks.copperWall,Team.sharded));
                boolean near=mode%2==1 || unit.within(b,Vars.tilesize*block.size*1.2f+Vars.tilesize*5f);
                boolean valid=near && block.buildVisibility!=BuildVisibility.hidden
                    && b.canPickup() && carrier.canPickup(b);
                boolean rust=in.readBoolean();
                if(valid!=rust)fail(block,"admission","carrier="+unit.type+" layout="+mode+" JAR="+valid);
                attempts++;
                if(valid)accepted++;
                if(rust)body(b,in.readNBytes(in.readInt()));
            }
        }
    }
    // Keep the official world running while Oxide reopens its JSON checkpoint.
    // A vacant tile must agree in the simulation and the late-join map.
    static int relocations, cells, landed, blocked;
    static void move(DataInputStream in,Block block)throws Exception{
        if(in.readShort()!=block.id)throw new AssertionError("relocation order "+block);
        var probes=new int[in.readInt()];
        for(int i=0;i<probes.length;i++)probes[i]=in.readInt();
        var team=Team.sharded;
        for(int y=0;y<144;y++)for(int x=0;x<144;x++)
            Vars.world.tiles.set(x,y,new mindustry.world.Tile(x,y,33,0,0));
        var home=Vars.world.tile(44,104);
        var destination=Vars.world.tile(32,94);
        home.setBlock(block,team,0);
        destination.setBlock(Blocks.copperWallLarge,team,0);
        var oct=Vars.content.unit(24).create(team);
        var carrier=(Payloadc)oct;
        int step=0;
        for(int op:new int[]{0,1,2,3,4,2,3,2,1,2,3,2}){
            var at=step>=3 && step<10?destination:home;
            oct.set(at.worldx()+block.offset,at.worldy()+block.offset);
            boolean ok=true;
            if(op==1){
                var b=at.build;
                ok=b!=null && b.canPickup() && carrier.canPickup(b);
                if(ok)carrier.pickup(b);
            }else if(op==3){
                ok=carrier.dropLastPayload();
                if(ok)landed++;else blocked++;
            }else if(op==4){
                destination.remove();
            }
            boolean rust=in.readBoolean();
            int cargo=in.readUnsignedByte();
            if(ok!=rust || carrier.payloads().size!=cargo)
                fail(block,"relocation","step="+step+" JAR="+ok+" cargo="+carrier.payloads().size+" Rust="+rust+"/"+cargo);
            for(int p:probes){
                var t=Vars.world.tile(p);
                int actual=t.block().id, origin=t.build==null?-1:t.build.pos();
                int sim=in.readShort(),link=in.readInt(),join=in.readShort();
                if(sim!=actual || link!=origin || join!=actual)
                    fail(block,"occupancy","step="+step+" at="+t.x+","+t.y+" JAR="+actual+"/"+origin+" Rust="+sim+"/"+link+"/"+join);
                cells++;
            }
            step++;
            relocations++;
        }
    }
    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"carrying.bin"))))){
            for(Block block:Vars.content.blocks())if(block.hasBuilding())verify(in,block);
            if(in.read()!=-1)throw new AssertionError("trailing blocks");
        }
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"relocation.bin"))))){
            for(int id:new int[]{216,217,245,257,266,306,307,345,346,349})move(in,Vars.content.block(id));
            if(in.read()!=-1)throw new AssertionError("trailing relocations");
        }
        if(!errors.isEmpty())throw new AssertionError(errors.size()+" divergent blocks");
        System.out.println("OK pickup build="+Version.buildString()+" blocks="+blocks+" attempts="+attempts
            +" admitted="+accepted+" bodies="+bodies+" steps="+relocations+" landed="+landed+" blocked="+blocked+" cells="+cells);
    }
}
