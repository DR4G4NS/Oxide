import arc.Core;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.io.JsonIO;
import mindustry.type.*;
import mindustry.ui.dialogs.CheckResearchView;
import mindustry.world.Tile;

/** Real Schematic decoder, launch resource persistence, placement and
 * archived-sector debits. No game files are written outside the fixture. */
public final class CheckLaunch {
    static int sample, placed, charge, cargoTotal;
    static void eq(String field,int rust,int jar){
        if(rust!=jar)throw new AssertionError(sample+" "+field+" Rust="+rust+" JAR="+jar);
    }
    static void play(DataInputStream in)throws Exception{
        Vars.state=new GameState();
        Vars.state.set(GameState.State.playing);
        Vars.indexer=new mindustry.ai.BlockIndexer();
        Vars.universe=new Universe();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Sector from=CheckCampaign.sector(in.readUTF()), to=CheckCampaign.sector(in.readUTF());
        from.save=CheckResearchView.saves().new SaveSlot(new arc.files.Fi("unused.msav"));
        from.info=new SectorInfo();
        from.info.hasCore=true;
        from.info.storageCapacity=20000;
        Vars.state.rules.sector=to;
        int size=in.readInt();
        Schematic design=size==0 ? new Schematic[]{Loadouts.basicShard,Loadouts.basicFoundation,
            Loadouts.basicNucleus,Loadouts.basicBastion}[sample]:
            Schematics.read(new ByteArrayInputStream(in.readNBytes(size)));
        if(size!=0){
            var encoded=new ByteArrayOutputStream();
            Schematics.write(design,encoded);
            if(!"{0:{lead:1}}".equals(design.tags.get("contentMap")))throw new AssertionError("MSCH content map");
            design=Schematics.read(new ByteArrayInputStream(encoded.toByteArray()));
        }
        var resources=new ItemSeq();
        for(var item:Vars.content.items())from.info.items.set(item,20000);
        if(to.allowLaunchLoadout()){
            resources.add(Items.copper,137);
            resources.add(Items.lead,45);
        }else{
            for(var stack:ItemStack.with(Items.copper,100,Items.beryllium,555,Items.silicon,135)){
                if(stack.item.isOnPlanet(from.planet))resources.add(stack);
            }
        }
        Vars.universe.updateLaunchResources(resources);
        Vars.universe.updateLoadout(design.findCore(),design);
        var cost=design.requirements();
        from.removeItems(cost);
        from.removeItems(Vars.universe.getLaunchResources());
        Schematics.placeLaunchLoadout(12,12);
        var core=Vars.world.tile(12,12).build;
        for(var item:Vars.content.items()){
            eq("cost "+item,in.readInt(),cost.get(item));
            eq("cargo "+item,in.readInt(),core.items.get(item));
            eq("balance "+item,in.readInt(),from.info.items.get(item));
            charge+=cost.get(item);
            cargoTotal+=core.items.get(item);
        }
        eq("buildings",in.readInt(),design.tiles.size);
        for(int i=0;i<design.tiles.size;i++){
            var building=Vars.world.tile(in.readInt()).build;
            if(building==null)throw new AssertionError("empty destination");
            eq("block",in.readShort(),building.block.id);
            eq("rotation",in.readUnsignedByte(),building.rotation);
            eq("config",in.readShort(),building.config() instanceof Item item ? item.id:-1);
            placed++;
        }
    }
    public static void main(String[] args)throws Exception {
        var dir=Path.of(args[0]);
        mindustry.graphics.CacheLayer.init();
        CheckRoundState.init(dir);
        Core.settings.setJson(JsonIO.json);
        Loadouts.load();
        int routes=CheckRoutes.verify(dir);
        CheckSchematic.verify(dir);
        CheckSchematic.linked(dir);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("loadout.bin"))))){
            for(var block:Vars.content.blocks()){
                eq(block.name,in.readInt(),block.schematicPriority);
                for(var planet:new Planet[]{Planets.serpulo,Planets.erekir}){
                    eq(block.name+" "+planet,in.readUnsignedByte(),
                        block.supportsEnv(planet.defaultEnv) && block.isOnPlanet(planet)?1:0);
                }
            }
            int[] sectors={246,244,242,27};
            for(int mask=0;mask<16;mask++){
                for(int bit=0;bit<sectors.length;bit++){
                    var sector=Planets.serpulo.sectors.get(sectors[bit]);
                    sector.save=(mask & (1<<bit))==0 ? null :
                        CheckResearchView.saves().new SaveSlot(new arc.files.Fi("unused.msav"));
                    sector.info=new SectorInfo();
                    sector.info.hasCore=sector.save!=null;
                    sector.info.attack=sector.info.waves=false;
                }
                eq("sector 27 shield "+mask,in.readUnsignedByte(),Planets.serpulo.sectors.get(27).isShielded()?0:1);
            }
            for(sample=0;sample<5;sample++)play(in);
            if(in.read()!=-1)throw new AssertionError("trailing loadout data");
        }
        System.out.println("OK launch build="+Version.buildString()+" deployments="+sample+
            " blocks="+placed+" requirements="+charge+" cargo="+cargoTotal+" environments=894 shields=16 routes="+routes);
    }
}
