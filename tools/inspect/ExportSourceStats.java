import arc.Core;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.world.blocks.payloads.PayloadSource;

/** Content offered by a sandbox payload source, including visibility gates. */
public final class ExportSourceStats {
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
        var rules=Vars.state.rules;
        var source=(PayloadSource)Vars.content.blocks().find(b->b instanceof PayloadSource);
        System.out.println("# id kind content serpulo erekir normal sandbox fog lighting editor privileged");
        for(var b:Vars.content.blocks()){
            rules.planet=Planets.sun;
            rules.infiniteResources=rules.fog=rules.lighting=rules.editor=rules.allowEditWorldProcessors=false;
            boolean normal=source.canProduce(b);
            rules.infiniteResources=true;
            boolean sandbox=source.canProduce(b);
            rules.infiniteResources=false;
            rules.fog=true;
            boolean fog=source.canProduce(b);
            rules.fog=false;
            rules.lighting=true;
            boolean lighting=source.canProduce(b);
            rules.lighting=false;
            rules.allowEditWorldProcessors=true;
            boolean privileged=source.canProduce(b);
            rules.allowEditWorldProcessors=false;
            rules.editor=true;
            boolean editor=source.canProduce(b);
            if(!(normal||sandbox||fog||lighting||editor||privileged))continue;
            if(!b.hasBuilding())throw new IllegalStateException(b.name);
            System.out.println(index+++"\t1\t"+b.id+"\t"+b.isOnPlanet(Planets.serpulo)+"\t"+b.isOnPlanet(Planets.erekir)+"\t"+normal+"\t"+sandbox+"\t"+fog+"\t"+lighting+"\t"+editor+"\t"+privileged);
        }
        for(var u:Vars.content.units()){
            if(u.removed||u.isHidden())continue;
            System.out.println(index+++"\t6\t"+u.id+"\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue");
        }
    }
}
