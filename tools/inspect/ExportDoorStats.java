import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.world.blocks.defense.AutoDoor;

/** Physical trigger area and scan period of the automatic door. */
public final class ExportDoorStats {
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\tblock\tperiod\tmargin");
        int count=0;
        for(var b:Vars.content.blocks())if(b instanceof AutoDoor door){
            if(!door.noUpdateDisabled || !door.teamPassable)throw new AssertionError(door.name);
            System.out.println(count+++"\t"+door.id+"\t"+door.checkInterval+"\t"+door.triggerMargin);
        }
        if(count!=1)throw new AssertionError("automatic door count "+count);
    }
}
