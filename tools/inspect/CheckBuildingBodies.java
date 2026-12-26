import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.world.Block;
import mindustry.world.blocks.payloads.BuildPayload;
import mindustry.world.blocks.payloads.Payload;
import mindustry.world.blocks.payloads.PayloadDeconstructor.PayloadDeconstructorBuild;

/** Client and save readers for each initialized building type. */
public final class CheckBuildingBodies {
    static int count, failed, nested;
    static void carried(Block block,byte revision,byte[] raw)throws IOException{
        var stream=new ByteArrayOutputStream();
        var out=new DataOutputStream(stream);
        out.writeBoolean(true);
        out.writeByte(Payload.payloadBlock);
        out.writeShort(block.id);
        out.writeByte(revision);
        out.write(raw);
        out.writeInt(0x34567801);
        var in=new DataInputStream(new ByteArrayInputStream(stream.toByteArray()));
        Payload payload=Payload.read(Reads.get(in));
        if(!(payload instanceof BuildPayload p) || p.build.block!=block || p.build.team!=Team.sharded
            || p.build.health!=block.health || in.readInt()!=0x34567801 || in.available()!=0)
            throw new AssertionError("nested building boundary");
        ++nested;
    }
    static Building create(Block block){
        var build=block.newBuilding().create(block,Team.sharded);
        build.tile=Vars.world.tile(16,16);
        build.set(128,128);
        return build;
    }
    static void check(Block block,byte revision,byte[] raw,boolean save,boolean extra,boolean enabled) {
        String label=block.id+" "+block.name+(save?" save":" sync");
        try {
            var t=create(block);
            if(t.version()!=revision)throw new AssertionError("revision "+revision+" JAR "+t.version());
            var source=new DataInputStream(new ByteArrayInputStream(raw));
            if(save)t.readAll(Reads.get(source),revision);
            else t.readSync(Reads.get(source),revision);
            if(source.available()!=0)throw new AssertionError(source.available()+" trailing bytes");
            if(t.health!=block.health||t.team!=Team.sharded||t.enabled!=enabled)throw new AssertionError("base "+t.health+"/"+block.health+" team "+t.team+" enabled "+t.enabled);
            var live=new ByteArrayOutputStream();
            create(block).writeBase(Writes.get(new DataOutputStream(live)));
            byte expected=live.toByteArray()[8];
            if(extra){
                expected |= 48;
                if(t.timeScale()!=1.75f || t.lastDisabler!=Vars.world.build(2,2)
                    || t.visibleFlags!=(Long.MIN_VALUE|0x402L) || raw[6]!=4)
                    throw new AssertionError("lost time scale, disabler or visibility");
                var modified=new ByteArrayOutputStream();
                t.writeBase(Writes.get(new DataOutputStream(modified)));
                byte[] header=modified.toByteArray();
                var read=new DataInputStream(new ByteArrayInputStream(header,header.length-22,22));
                if(read.readFloat()!=1.75f||read.readFloat()!=17.25f||read.readInt()!=((2<<16)|2))
                    throw new AssertionError("lost modifiers on round trip");
            }
            if(raw[8]!=expected)throw new AssertionError("modules "+raw[8]+" JAR "+expected);
            if(!extra) {
                float rustEff=t.efficiency,rustOptional=t.optionalEfficiency;
                if(t instanceof mindustry.world.blocks.production.Pump.PumpBuild pump && t.liquids.get(mindustry.content.Liquids.water)>0)
                    pump.liquidDrop=mindustry.content.Liquids.water;
                if(t instanceof mindustry.world.blocks.distribution.ItemBridge.ItemBridgeBuild bridge)
                    bridge.hadValidLink=bridge.link!=-1;
                t.updateConsumption();
                if((int)(rustEff*255)!=(int)(t.efficiency*255)||(int)(rustOptional*255)!=(int)(t.optionalEfficiency*255))
                    throw new AssertionError("consumption "+rustEff+" "+rustOptional+" vs "+t.efficiency+" "+t.optionalEfficiency);
                t.enabled=false;
                t.updateConsumption();
                if(t.efficiency!=0||t.optionalEfficiency!=0)throw new AssertionError("disabled consumption");
            }
            if(save)carried(block,revision,raw);
            ++count;
        }catch(Throwable error){
            ++failed;
            System.err.println(label+" length="+raw.length+" "+error);
        }
    }
    public static void main(String[] args) throws Exception{
        Version.init();
        CheckTerrain.init();
        Vars.world.tile(2,2).setBlock(mindustry.content.Blocks.microProcessor,Team.sharded,0);
        Vars.state.rules.fog=true;
        var path=Path.of(args[0],"block-bodies.bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            for(var block:Vars.content.blocks()){
                if(!block.hasBuilding())continue;
                for(int fixture=0;fixture<3;fixture++){
                    boolean extra=fixture==1,enabled=fixture!=2;
                    if(in.readShort()!=block.id)throw new AssertionError("ID "+block.id);
                    if(in.readBoolean()!=block.flags.contains(mindustry.world.meta.BlockFlag.synced))
                        throw new AssertionError("periodic sync "+block.name);
                    byte version=in.readByte();
                    byte[] sync=in.readNBytes(in.readInt());
                    byte[] save=in.readNBytes(in.readInt());
                    check(block, version, sync, false,extra,enabled);
                    check(block, save[0], Arrays.copyOfRange(save,1,save.length), true,extra,enabled);
                }
            }
            for(int id:new int[]{263,284,349,353,354,366}){
                if(in.readShort()!=id)throw new AssertionError("partial power ID");
                var block=Vars.content.block(id);
                byte[] sync=in.readNBytes(in.readInt());
                byte[] save=in.readNBytes(in.readInt());
                check(block,save[0],sync,false,false,true);
                check(block,save[0],Arrays.copyOfRange(save,1,save.length),true,false,true);
            }
            if(in.read()!=-1)throw new AssertionError("extra building records");
        }
        int[] chain={271,399,402,404,393,396,408,416};
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"nested.bin"))))){
            for(int i=0;i<chain.length;i++){
                Payload payload=Payload.read(Reads.get(in));
                for(int j=i;j>=0;j--){
                    if(!(payload instanceof BuildPayload p) || p.build.block.id!=chain[j])
                        throw new AssertionError("missing nested payload "+chain[j]);
                    if(j==0 && (p.build.items.total()!=43 || p.build.items.get(3)!=19))
                        throw new AssertionError("lost nested inventory");
                    payload=p.build instanceof PayloadDeconstructorBuild d ? d.deconstructing : p.build.getPayload();
                }
                if(payload!=null || in.readInt()!=0x34567801)throw new AssertionError("nested payload boundary");
            }
            if(in.read()!=-1)throw new AssertionError("extra nested records");
        }
        if(failed!=0)throw new AssertionError(failed+" building bodies differed");
        System.out.println("OK building bodies build="+Version.buildString()+" frames="+count+" nested="+nested+" chains="+chain.length);
    }
}
