import arc.struct.StringMap;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Items;
import mindustry.game.SectorInfo;
import mindustry.maps.generators.FileMapGenerator;
import mindustry.type.Sector;
import mindustry.ui.dialogs.CheckResearchView;

/** Select launch origins with the official planet generators and count
 * surrounding enemy bases using the live state of the same sector grid. */
final class CheckRoutes {
    static int verify(Path dir) throws Exception {
        int count=0;
        Vars.waves=new mindustry.game.Waves();
        var saves=CheckResearchView.saves();
        var save=saves.new SaveSlot(new arc.files.Fi("unused.msav"));
        var map=new mindustry.maps.Map(null,32,32,
            StringMap.of("rules","{loadout:[{item:silicon,amount:80}]}"),false);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("routes.bin"))))){
            if(!in.readUTF().equals(InspectCampaign.grid()))throw new AssertionError("sector grid");
            for(;count<2912;count++){
                var id=in.readUTF();
                var dst=CheckCampaign.sector(id);
                if(dst.preset!=null)dst.preset.generator=new FileMapGenerator(map,dst.preset);
                String selected=in.readUTF();
                var bases=new ArrayList<Sector>();
                for(int n=in.readUnsignedByte();n>0;n--){
                    var sector=CheckCampaign.sector(in.readUTF());
                    bases.add(sector);
                    sector.info=new SectorInfo();
                    sector.save=save;
                    sector.info.hasCore=true;
                    sector.info.bestCoreType=Vars.content.block(in.readShort());
                    sector.info.waves=in.readBoolean();
                    sector.info.attack=false;
                    sector.info.items.set(Items.silicon,in.readInt());
                }
                var from=dst.planet.generator.findLaunchCandidate(dst,selected.isEmpty()?null:CheckCampaign.sector(selected));
                int source=in.readShort(), actual=from==null?-1:from.id;
                int threats=in.readUnsignedByte(),nearby=0;
                for(var other:dst.near()){
                    if(other.hasEnemyBase() && !other.hasBase() && (other.preset==null || !other.preset.requireUnlock))nearby++;
                }
                if(source!=actual || threats!=nearby){
                    throw new AssertionError(id+" case="+count+" rust="+source+"/"+threats+" jar="+actual+"/"+nearby);
                }
                for(var sector:bases){
                    sector.save=null;
                    sector.info=new SectorInfo();
                }
            }
            if(in.read()!=-1)throw new AssertionError("extra routes");
        }
        return count;
    }
}
