import arc.Events;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.Objects;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.game.EventType.*;
import mindustry.gen.ResearchedCallPacket;
import mindustry.io.*;
import mindustry.type.*;
import mindustry.ui.dialogs.CheckResearchView;
import mindustry.world.Tile;

/** Official save reader, planet presets, host research, objective and wire
 * behavior for both vanilla trees. No render loop or local game files. */
public final class CheckCampaign {
    static String step;
    static int paid, payments, unlocks, scenarios;
    static void eq(String key,Object rust,Object jar){
        if(!Objects.equals(rust,jar))throw new AssertionError(step+" "+key+" Rust="+rust+" JAR="+jar);
    }

    static void rules(DataInputStream input) throws IOException {
        Vars.waves=new Waves();
        for(var preset:Vars.content.sectors()){
            if(preset.sector==null || preset.sector.preset!=preset)continue;
            for(int i=0;i<2;i++){
                step=preset.name+" variant "+i;
                var save=new SaveReadState(Vars.world.makeSectorContext(preset.sector));
                save.ruleString=input.readUTF();
                SaveIO.getSaveWriter().readRules(save);
                Rules official=Vars.state.rules;
                preset.rules.get(official);
                Events.fire(new WorldLoadEvent());
                official.cloudColor=preset.planet.landCloudColor;
                preset.planet.applyRules(official);
                var rust=JsonIO.read(Rules.class,input.readUTF());
                // Compare the receiving side on both connections. Reading
                // a missing SpawnGroup.effect materializes StatusEffects.none.
                var received=JsonIO.read(Rules.class,JsonIO.write(official));
                // TeamRules.get initializes defaults lazily (including
                // derelict defaults). Force every slot on both builds.
                for(var team:Team.all){
                    received.teams.get(team);
                    rust.teams.get(team);
                }
                CheckLiveRules.match(step,received,rust);
                scenarios++;
            }
        }
    }

    static void packets(DataInputStream in) throws IOException {
        Vars.net=CheckRoundState.recipient;
        Vars.state.rules=new Rules();
        Vars.state.rules.sector=Planets.serpulo.sectors.get(170);
        for(var node:TechTree.all){
            step=in.readUTF();
            var bytes=ByteBuffer.wrap(in.readNBytes(in.readUnsignedShort()));
            var p=(ResearchedCallPacket)CheckRoundState.codec.read(bytes);
            eq("remaining",bytes.remaining(),0);
            p.handled();
            eq("tree order",step,node.content.name);
            eq("content",p.content,node.content);
            p.handleClient();
            if(!Vars.state.rules.researched.contains(node.content))throw new AssertionError(step);
        }
        eq("unique",367,Vars.state.rules.researched.size);
    }

    static Sector sector(String id){
        var parts=id.split("-");
        return Vars.content.planets().find(p->p.name.equals(parts[0])).sectors.get(Integer.parseInt(parts[1]));
    }

    static void research(DataInputStream input) throws Exception {
        var dialog=CheckResearchView.make();
        var ctl=CheckResearchView.controls();
        var saves=CheckResearchView.saves();
        Vars.state=new GameState();
        Vars.state.set(GameState.State.paused);
        Vars.indexer=new mindustry.ai.BlockIndexer();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        for(var entry:TechTree.all)entry.content.clearUnlock();
        for(var planet:Vars.content.planets())for(var s:planet.sectors)s.save=null;
        Sector[] base=new Sector[5];
        int[] stock=new int[5];
        for(int i=0;i<base.length;i++){
            var sector=base[i]=sector(input.readUTF());
            sector.info=new SectorInfo();
            sector.save=saves.new SaveSlot(new arc.files.Fi("unused.msav"));
            stock[i]=input.readInt();
            sector.info.waves=input.readBoolean();
            sector.info.hasCore=true;
            sector.info.storageCapacity=500;
        }
        Items.copper.unlock();
        Item item=Vars.content.item(input.readShort());
        var r=Vars.state.rules;
        r.sector=base[0];
        r.planet=base[0].planet;
        r.waves=true;
        var pos=Vars.world.tile(12,12);
        pos.setBlock(r.planet.defaultCore,r.defaultTeam,0);
        pos.build.onProximityUpdate();
        r.defaultTeam.items().set(item,stock[0]);
        for(int i=1;i<base.length;i++)base[i].info.items.set(item,stock[i]);
        item.unlock();
        ctl.checkAutoUnlocks();
        for(int action=0;action<4;action++){
            step=input.readUTF();
            var project=TechTree.all.find(n->n.content.name.equals(step));
            if(action==2){
                r.defaultTeam.items().set(item,200);
                project.setupRequirements(project.requirements);
            }
            if(!project.parent.content.unlocked() || project.objectives.contains(o->!o.complete()))
                throw new AssertionError("premature purchase "+step);
            var before=project.finishedRequirements[0].amount;
            boolean reversed=dialog.pay(project,base[1],base[2]);
            ctl.checkAutoUnlocks();
            int contributed=project.finishedRequirements[0].amount;
            eq("completion",input.readBoolean(),project.content.unlocked());
            eq("spent",input.readInt(),contributed-before);
            eq("saved",input.readInt(),project.content.unlocked()?0:contributed);
            eq("objective",new MapObjectives.ResearchObjective(project.content).update(),project.content.unlocked());
            for(boolean reverse:new boolean[]{false,true}){
                for(var sector:base){
                    int expected=input.readInt();
                    if(reverse==reversed)eq("base "+sector,expected,sector.items().get(item));
                }
            }
            paid+=contributed-before;
            payments++;
            if(project.content.unlocked())unlocks++;
        }
        step=input.readUTF();
        var next=TechTree.all.find(n->n.content.name.equals(step)).content;
        eq("before capture",input.readBoolean(),next.unlocked());
        r.waves=false;
        ctl.checkAutoUnlocks();
        eq("after capture",input.readBoolean(),next.unlocked());
    }

    public static void main(String[] args)throws Exception{
        Path dir=Path.of(args[0]);
        CheckRoundState.init(dir);
        try(var input=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("campaign.bin"))))){
            eq("technology table",input.readUTF(),InspectCampaign.research());
            rules(input);
            packets(input);
            research(input);
            research(input);
            eq("trailing bytes",input.read(),-1);
        }
        System.out.println("OK campaign build="+Version.buildString()+" presets="+scenarios+" packets="+TechTree.all.size
            +" payments="+payments+" items="+paid+" completions="+unlocks);
    }
}
