import arc.Core;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.world.Block;
import mindustry.world.blocks.payloads.Constructor;

/** Default visible recipe filters evaluated after the planet content is loaded. */
public final class ExportConstructionStats {
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state=new GameState();
        Vars.content.init();
        Vars.indexer=new mindustry.ai.BlockIndexer();
        Vars.state.set(GameState.State.playing);
        int index=0;
        System.out.println("# id block producer serpulo erekir normal sandbox fog editor build_time");
        for(Block b:Vars.content.blocks()){
            for(Block p:Vars.content.blocks()){
                if(!(p instanceof Constructor c))continue;
                Vars.state.rules.planet=Planets.sun;
                Vars.state.rules.infiniteResources=false;
                Vars.state.rules.editor=false;
                Vars.state.rules.fog=false;
                boolean normal=c.canProduce(b);
                Vars.state.rules.infiniteResources=true;
                boolean sandbox=c.canProduce(b);
                Vars.state.rules.infiniteResources=false;
                Vars.state.rules.fog=true;
                boolean fog=c.canProduce(b);
                Vars.state.rules.editor=true;
                Vars.state.rules.infiniteResources=true;
                boolean editor=c.canProduce(b);
                if(!normal && !sandbox && !fog && !editor)continue;
                Vars.state.rules.planet=Planets.serpulo;
                boolean serpulo=c.canProduce(b);
                Vars.state.rules.planet=Planets.erekir;
                boolean erekir=c.canProduce(b);
                System.out.println(index+++"\t"+b.id+"\t"+p.id+"\t"+serpulo+"\t"+erekir+"\t"+normal+"\t"+sandbox+"\t"+fog+"\t"+editor+"\t"+b.buildTime);
            }
        }
    }
}
