import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.game.Team;
import mindustry.logic.LAccess;

/** Packed values observed by the headless color sensor. Row ids index
 * each content family independently. Missing entries have zero padding. */
public final class ExportColorStats {
    static long bits(double value){
        if(!Double.isFinite(value))throw new AssertionError("invalid color");
        return Double.doubleToRawLongBits(value) & 0xffffffffL;
    }
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\tblock\titem\tliquid\tteam");
        for(var block:Vars.content.blocks()){
            int i=block.id;
            long item=i<Vars.content.items().size ? bits(Vars.content.item(i).sense(LAccess.color)) : 0;
            long liquid=i<Vars.content.liquids().size ? bits(Vars.content.liquid(i).sense(LAccess.color)) : 0;
            long team=i<Team.all.length ? bits(Team.get(i).sense(LAccess.color)) : 0;
            System.out.println(i+"\t"+bits(block.sense(LAccess.color))+"\t"+item+"\t"+liquid+"\t"+team);
        }
    }
}
