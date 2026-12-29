import arc.files.Fi;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.TechTree;
import mindustry.content.TechTree.TechNode;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.type.*;
import mindustry.ui.dialogs.CheckResearchView;
import mindustry.world.Tile;

/** Play both trees on a new host. Only the visits, capture boundaries,
 * production events and deposits are inputs. The JAR decides the grants
 * and charges, including the saved progress loaded before each payment. */
public final class CheckResearchTree {
    static int visits, captures, payments, completed, spent, readings, steps;
    static String context;
    static void require(boolean condition, String reason){
        if(!condition)throw new AssertionError(context+" "+reason);
    }

    static void visit(TechNode node,Saves saves){
        var preset=(SectorPreset)node.content;
        var sector=preset.sector;
        require(preset.unlocked() && !sector.isShielded() && !sector.hasBase(),"illegal visit");
        Vars.state=new GameState();
        Vars.state.set(GameState.State.paused);
        Vars.indexer=new mindustry.ai.BlockIndexer();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var rules=Vars.state.rules;
        rules.sector=sector;
        rules.planet=sector.planet;
        sector.save=saves.new SaveSlot(new Fi("unused.msav"));
        var info=sector.info=new SectorInfo();
        info.hasCore=true;
        info.attack=rules.attackMode=preset.captureWave==0;
        info.waves=rules.waves=!info.attack;
        var site=Vars.world.tile(12,12);
        site.setBlock(rules.planet.defaultCore,rules.defaultTeam,0);
        site.build.onProximityUpdate();
        info.storageCapacity=rules.defaultTeam.core().storageCapacity;
        visits++;
    }

    static void pay(TechNode node,DataInputStream in,CheckResearchView dialog)throws IOException{
        var core=Vars.state.rules.defaultTeam.core();
        require(node.content.locked() && node.parent.content.unlocked(),"locked parent or completed project");
        require(core.items.empty(),"unspent prior delivery");
        node.setupRequirements(node.requirements);
        int charged=0;
        for(var cost:node.requirements){
            int amount=in.readInt();
            require(amount>=0 && amount<=core.storageCapacity,"deposit exceeds capacity");
            core.items.set(cost.item,amount);
            charged+=amount;
        }
        dialog.spend(node);
        require(core.items.empty(),"deposited items not removed");
        node.setupRequirements(node.requirements);
        for(int i=0;i<node.requirements.length;i++){
            var credit=node.finishedRequirements[i];
            int expected=in.readInt();
            int actual=credit.amount;
            if(node.content.unlocked()){
                require(actual==node.requirements[i].amount,"unpaid "+credit.item);
                actual=0;
            }
            if(expected!=actual)throw new AssertionError(context+" "+credit.item+" Rust="+expected+" JAR="+actual);
        }
        if(node.content.unlocked())completed++;
        payments++;
        spent+=charged;
    }

    static void compare(DataInputStream in)throws IOException{
        for(var check:TechTree.all){
            int bits=check.content.unlocked()?1:0;
            if((check.parent==null || check.parent.content.unlocked()) && !check.objectives.contains(o->!o.complete()))
                bits|=2;
            if(check.content instanceof SectorPreset preset && !preset.sector.isShielded() &&
                (preset.sector.hasBase() || !preset.requireUnlock || preset.unlocked()))bits|=4;
            int expected=in.readUnsignedByte();
            if(bits!=expected)throw new AssertionError(context+" checking "+check.content+" Rust="+expected+" JAR="+bits);
            readings++;
        }
    }

    public static void main(String[] args)throws Exception{
        var dir=Path.of(args[0]);
        CheckRoundState.init(dir);
        var dialog=CheckResearchView.make();
        var control=CheckResearchView.controls();
        var saves=CheckResearchView.saves();
        for(var project:TechTree.all){
            project.content.clearUnlock();
            project.reset();
        }
        try(var input=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("progression.bin"))))){
            for(int action;(action=input.readUnsignedByte())!=0;){
                var node=TechTree.all.get(input.readUnsignedShort());
                context="step "+(++steps)+" action "+action+" "+node.content;
                switch(action){
                    case 1 -> visit(node,saves);
                    case 2 -> {
                        var rules=Vars.state.rules;
                        require(rules.sector.preset==node.content && rules.sector.isAttacked(),"invalid capture");
                        rules.sector.info.attack=rules.sector.info.waves=rules.waves=rules.attackMode=false;
                        captures++;
                    }
                    case 3 -> {
                        require(node.content instanceof Item || node.content instanceof Liquid,"invalid discovery");
                        node.content.unlock();
                    }
                    case 4 -> pay(node,input,dialog);
                    default -> throw new AssertionError(context);
                }
                control.checkAutoUnlocks();
                compare(input);
            }
            require(input.read()==-1,"trailing actions");
        }
        require(TechTree.all.count(n->n.content.locked())==0,"incomplete tree");
        System.out.println("OK research tree build="+Version.buildString()+" visits="+visits+" captures="+captures+
            " projects="+completed+" payments="+payments+" items="+spent+" checks="+readings);
    }
}
