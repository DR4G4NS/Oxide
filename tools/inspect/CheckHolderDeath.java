import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.entities.Puddles;
import mindustry.game.Team;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.BuildPayload;

/** Destroy a holder before or after its input enters a separate work slot.
 * Compare the resulting blasts, puddles and arcs over the whole callback queue. */
public final class CheckHolderDeath {
    static int cases,hurt,pools,destroyed;
    static void trial(DataInputStream data)throws IOException{
        int host=data.readShort(),mode=data.readUnsignedByte();
        boolean working=data.readBoolean(),enabled=data.readBoolean();
        Vars.state.rules.damageExplosions=enabled;
        Vars.state.rules.unitPayloadsExplode=false;
        for(Tile t:Vars.world.tiles){
            Vars.world.tiles.setPuddle(t.array(),null);
            Vars.world.tiles.setFire(t.array(),null);
        }
        CheckDeath.kill(CheckDeath.setup(0));
        var tile=Vars.world.tile(15,14);
        tile.setBlock(Vars.content.block(host),Team.sharded,0);
        var outer=tile.build;
        var cargo=new BuildPayload(Vars.content.block(new int[]{345,345,290,306}[mode]),Team.sharded);
        var b=cargo.build;
        switch(mode){
            case 0->b.items.add(Items.blastCompound,10);
            case 1->b.items.add(Items.pyratite,20);
            case 2->b.liquids.add(Vars.content.liquid(2),30);
            case 3->b.power.status=1;
        }
        if(host==408 || host==409)outer.items.add(Items.sporePod,18);
        var source=outer;
        if(!working && host>401){
            var cell=Vars.world.tile(9,14);
            cell.setBlock(Blocks.router,Team.sharded,0);
            source=cell.build;
        }
        outer.handlePayload(source,cargo);
        if(working){
            Time.delta=1;
            outer.update();
            if(outer.getPayload()!=null)throw new AssertionError("unprocessed "+host);
        }
        Mathf.rand.setSeed(1111);
        outer.kill();
        if(tile.build!=null || !outer.dead || b.dead==working)throw new AssertionError("invalid removal "+host);
        if(b.dead)destroyed++;
        for(int tick=1;tick<=24;tick++){
            CheckDeath.where="host="+host+" mode="+mode+" working="+working+" enabled="+enabled+" tick="+tick;
            Time.update();
            CheckDeath.sample(data);
            CheckBuildingDeath.checkPuddles(data);
        }
        for(Tile t:Vars.world.tiles)if(Puddles.get(t)!=null)pools++;
        if(CheckDeath.victim.health<2500)hurt++;
        cases++;
    }
    public static void main(String[] args)throws IOException{
        Version.init();
        CheckDeath.init();
        try(var data=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"holder-death.bin"))))){
            while(data.available()>0)trial(data);
        }
        System.out.println("OK holder death build="+Version.buildString()+" cases="+cases+" ticks="+cases*24+
            " destroyed="+destroyed+" projectiles="+CheckDeath.total+" hurt="+hurt+" pools="+pools);
        if(cases!=104 || destroyed!=88 || CheckDeath.total!=547 || hurt!=30 || pools!=62 || CheckDeath.mismatches!=0)
            throw new AssertionError("differences="+CheckDeath.mismatches);
    }
}
