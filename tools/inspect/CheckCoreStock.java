import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.net.Net;
import mindustry.type.ItemStack;

/** The sharded module and the module of an explicit owner must remain
 * independent even when both are visible through the same save. */
final class CheckCoreStock {
    static void check(DataInputStream in,Team team,int stage)throws IOException{
        for(var t:new Team[]{team,Team.sharded}){
            var core=t.core();
            int cap=in.readInt();
            if(core.storageCapacity!=cap)throw new AssertionError("team "+t.id+" storage "+cap+"/"+core.storageCapacity);
            for(var item:Vars.content.items()){
                int n=in.readInt(),actual=core.items.get(item);
                if(n!=actual)throw new AssertionError("team "+t.id+" stage "+stage+" "+item+" "+n+"/"+actual);
            }
        }
        var vault=Vars.world.build(13,10);
        if(vault.items!=team.core().items || vault.items==Team.sharded.core().items)
            throw new AssertionError("wrong vault link for "+team.id);
        CheckDucts.check(in,team.core(),stage);
        CheckDucts.check(in,vault,stage);
        CheckDucts.check(in,Team.sharded.core(),stage);
    }

    static void run(Path dir)throws Exception{
        Vars.net=new Net(null);
        Vars.logicVars=new mindustry.logic.GlobalVars();
        Vars.logicVars.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("stock-owners.bin"))))){
            for(int n=0;n<3;n++){
                var team=Team.get(in.readUnsignedByte());
                CheckWorldSave.load(dir.resolve("owner-"+team.id+".msav"));
                CheckCampaign.stopPathfinder();
                var r=Vars.state.rules;
                r.canGameOver=false;
                r.waves=false;
                r.coreIncinerates=false;
                r.planet=Planets.serpulo;
                r.loadout=ItemStack.list(Items.copper,15000,Items.lead,102);
                // Read the save before play() can replace its contents.
                check(in,team,0);
                team.core().items.clear();
                Team.sharded.core().items.clear();
                Vars.logic.play();
                check(in,team,1);
                team.core().items.set(Items.copper,179);
                Team.sharded.core().items.set(Items.lead,431);
                check(in,team,2);
                team.rules().fillItems=true;
                // SaveIO uses a local player during load. A dedicated
                // Logic update has no local client audio or player.
                var local=Vars.player;
                Vars.player=null;
                try{
                    Vars.logic.update();
                }finally{
                    Vars.player=local;
                }
                check(in,team,3);
            }
            if(in.read()!=-1)throw new AssertionError("trailing owner records");
        }
        System.out.println("Core stock saves=3 modules=24 items=528 sync=36");
    }
}
