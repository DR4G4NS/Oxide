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

/** Client and save readers for each initialized building type. */
public final class CheckBuildingBodies {
    static int count, failed;
    static Building create(Block block){
        var build=block.newBuilding().create(block,Team.sharded);
        build.tile=Vars.world.tile(16,16);
        build.set(128,128);
        return build;
    }
    static void check(Block block,byte revision,byte[] raw,boolean save,boolean extra) {
        String label=block.id+" "+block.name+(save?" save":" sync");
        try {
            var t=create(block);
            if(t.version()!=revision)throw new AssertionError("revision "+revision+" JAR "+t.version());
            var source=new DataInputStream(new ByteArrayInputStream(raw));
            if(save)t.readAll(Reads.get(source),revision);
            else t.readSync(Reads.get(source),revision);
            if(source.available()!=0)throw new AssertionError(source.available()+" trailing bytes");
            if(t.health!=block.health||t.team!=Team.sharded||!t.enabled)throw new AssertionError("base "+t.health+"/"+block.health+" team "+t.team+" enabled "+t.enabled);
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
                for(boolean extra:new boolean[]{false,true}){
                    if(in.readShort()!=block.id)throw new AssertionError("ID "+block.id);
                    if(in.readBoolean()!=block.flags.contains(mindustry.world.meta.BlockFlag.synced))
                        throw new AssertionError("periodic sync "+block.name);
                    byte version=in.readByte();
                    byte[] sync=in.readNBytes(in.readInt());
                    byte[] save=in.readNBytes(in.readInt());
                    check(block, version, sync, false,extra);
                    check(block, save[0], Arrays.copyOfRange(save,1,save.length), true,extra);
                }
            }
            if(in.read()!=-1)throw new AssertionError("extra building records");
        }
        if(failed!=0)throw new AssertionError(failed+" building bodies differed");
        System.out.println("OK building bodies build="+Version.buildString()+" frames="+count);
    }
}
