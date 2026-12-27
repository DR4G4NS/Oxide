import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.type.ItemStack;

/** Build and recovery costs after content initialization. */
public final class ExportCosts {
    static void print(int id, ItemStack[] items, float time){
        if(items.length==0)return;
        var row=new StringBuilder(Integer.toString(id));
        if(time>=0)row.append("\t").append(time);
        for(var s:items)row.append("\t").append(s.item.id).append(":").append(s.amount);
        System.out.println(row);
    }
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state=new GameState();
        Vars.content.init();
        switch(args[0]){
            case "unit_requirements" -> {
                System.out.println("# unit_id\tbuild_time\titem:amount...");
                for(var u:Vars.content.units())print(u.id,u.getTotalRequirements(),u.getBuildTime());
            }
            case "block_requirements" -> {
                System.out.println("# Generated from the local official Mindustry 8 ContentLoader; block-id<TAB>item-id:amount...");
                for(var b:Vars.content.blocks())print(b.id,b.requirements,-1);
            }
            case "block_build_times" -> {
                System.out.println("# Generated from the local official Mindustry 8 ContentLoader; block-id<TAB>build-time-ticks");
                for(var b:Vars.content.blocks())System.out.println(b.id+"\t"+b.buildTime);
            }
            default -> throw new IllegalArgumentException(args[0]);
        }
    }
}
