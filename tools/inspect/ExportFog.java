import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.world.blocks.defense.Radar;
import mindustry.world.blocks.defense.turrets.Turret;
import mindustry.world.meta.BlockFlag;

/** Tile radii for initialized vision sources, including ammo-dependent turrets. */
public final class ExportFog {
    public static void main(String[] args) {
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# kind\tid\tradius\trange\tmultiplier\tdiscovery_time");
        for(var type:Vars.content.units()){
            System.out.println("unit\t"+type.id+"\t"+type.fogRadius+"\t0\t0\t0");
        }
        for(var block:Vars.content.blocks()){
            if(!block.flags.contains(BlockFlag.hasFogRadius))continue;
            float range=block instanceof Turret t?t.range:0;
            float multiplier=block instanceof Turret t?t.fogRadiusMultiplier:0;
            float time=block instanceof Radar r?r.discoveryTime:0;
            System.out.println("block\t"+block.id+"\t"+block.fogRadius+"\t"+range+"\t"+multiplier+"\t"+time);
        }
    }
}
