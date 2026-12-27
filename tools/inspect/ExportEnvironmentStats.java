import arc.Core;
import java.util.Locale;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.core.ContentLoader;
import mindustry.world.blocks.power.ThermalGenerator;
import mindustry.world.blocks.production.*;
import mindustry.world.meta.Attribute;
import mindustry.world.meta.BuildVisibility;
import mindustry.world.blocks.storage.CoreBlock;
import mindustry.world.blocks.units.*;
import mindustry.world.blocks.environment.Floor;

/** Placement and production parameters after vanilla content initialization. */
public final class ExportEnvironmentStats {
    static int visibility(BuildVisibility v){
        if(v==BuildVisibility.hidden||v==BuildVisibility.debugOnly)return 0;
        if(v==BuildVisibility.shown)return 1;
        if(v==BuildVisibility.editorOnly)return 2;
        if(v==BuildVisibility.coreZoneOnly)return 3;
        if(v==BuildVisibility.worldProcessorOnly)return 4;
        if(v==BuildVisibility.sandboxOnly)return 5;
        if(v==BuildVisibility.campaignOnly)return 6;
        if(v==BuildVisibility.legacyLaunchPadOnly)return 7;
        if(v==BuildVisibility.notLegacyLaunchPadOnly)return 8;
        if(v==BuildVisibility.lightingOnly)return 9;
        if(v==BuildVisibility.fogOnly)return 10;
        throw new AssertionError("unrecognized build visibility");
    }
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\theat\tspores\twater\toil\tlight\tsand\tsteam\tattribute\tbase\tminimum\tboost\toutput\tmaximum\tscale_consumption\tthermal\tpump_amount\titem_time\ttier\tblocked\tdrill_time\thardness_multiplier\tliquid_boost\tdrill_warmup\tserpulo\terekir\tvisibility\tground\tcore_zone\tneeds_zone\tignore_darkness\twall_attribute\tassembly_size\tcargo_unit\tstatic_wall");
        for(var block:Vars.content.blocks()){
            var a=block.attributes;
            var pump=block instanceof Pump p?p:null;
            var solid=block instanceof SolidPump p?p:null;
            var drill=block instanceof Drill d?d:null;
            var thermal=block instanceof ThermalGenerator t?t:null;
            var crafter=block instanceof AttributeCrafter c?c:null;
            Attribute attribute=solid!=null?solid.attribute:thermal!=null?thermal.attribute:crafter!=null?crafter.attribute:null;
            int blocked=0;
            if(drill!=null && drill.blockedItems!=null)for(var item:drill.blockedItems)blocked|=1<<item.id;
            if(block instanceof BeamDrill beam && beam.blockedItems!=null)for(var item:beam.blockedItems)blocked|=1<<item.id;
            System.out.printf(Locale.ROOT,"%d\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%d\t%s\t%s\t%s\t%s\t%s\t%b\t%b\t%s\t%s\t%d\t%d\t%s\t%s\t%s\t%s\t%b\t%b\t%d\t%b\t%b\t%b\t%b\t%d\t%d\t%d\t%b%n",
                block.id,a.get(Attribute.heat),a.get(Attribute.spores),a.get(Attribute.water),a.get(Attribute.oil),
                a.get(Attribute.light),a.get(Attribute.sand),a.get(Attribute.steam),
                attribute==null?-1:attribute.id,solid!=null?solid.baseEfficiency:crafter!=null?crafter.baseEfficiency:0f,
                thermal!=null?thermal.minEfficiency:crafter!=null?crafter.minEfficiency:0f,
                crafter!=null?crafter.boostScale:0f,crafter!=null?crafter.outputScale:0f,crafter!=null?crafter.maxBoost:0f,
                crafter!=null&&crafter.scaleLiquidConsumption,thermal!=null,pump==null?0f:pump.pumpAmount,
                block instanceof Fracker f?f.itemUseTime:0f,
                drill!=null?drill.tier:0,blocked,drill!=null?drill.drillTime:0f,
                drill!=null?drill.hardnessDrillMultiplier:0f,drill!=null?drill.liquidBoostIntensity:0f,
                drill!=null?drill.warmupSpeed:0f,block.isOnPlanet(Planets.serpulo),block.isOnPlanet(Planets.erekir),
                visibility(block.buildVisibility),block instanceof Floor && !block.isOverlay() && block.id!=0,
                block instanceof Floor f && f.allowCorePlacement,block instanceof CoreBlock c && c.requiresCoreZone,
                block.ignoreBuildDarkness,block instanceof WallCrafter w?w.attribute.id:-1,
                block instanceof UnitAssembler u?u.areaSize:0,
                block instanceof UnitCargoLoader loader?loader.unitType.id:-1,block.isStatic());
        }
    }
}
