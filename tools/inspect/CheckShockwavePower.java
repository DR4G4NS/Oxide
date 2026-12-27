import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.content.Liquids;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.world.blocks.power.PowerGraph;

/** Verify the preview status of dry towers and the energy debited while reloading. */
public final class CheckShockwavePower {
    static int cases,active;
    static void run(DataInputStream in)throws Exception{
        resetGroups();
        var tower=CheckShockwave.place();
        int mode=in.readUnsignedByte();
        float scale=in.readFloat();
        Time.delta=in.readFloat();
        boolean solar=in.readBoolean();
        int cell=in.readUnsignedByte();
        CheckForce.label="shockwave graph "+cases;
        CheckForce.seen.clear();
        Team.sharded.rules().cheat=mode==4;
        if(scale!=1f)tower.applyBoost(scale,50f);
        tower.enabled=mode!=3;
        tower.reloadCounter=mode==2?80f:24f;
        tower.liquids.add(Liquids.cyanogen,in.readFloat());
        var graph=new PowerGraph(true);
        graph.add(tower);
        if(solar){
            var tile=Vars.world.tile(18,20);
            tile.setBlock(Blocks.solarPanel,Team.sharded);
            tile.build.updateTile();
            graph.add(tile.build);
        }
        Building battery=null;
        if(cell>0){
            var tile=Vars.world.tile(22,20);
            tile.setBlock(Blocks.battery,Team.sharded);
            battery=tile.build;
            battery.power.status=cell==2?1375f/4000f:0f;
            graph.add(battery);
        }
        tower.updateConsumption();
        float demand=graph.getPowerNeeded();
        CheckForce.same("demand",in.readFloat(),demand);
        if(demand>0f)active++;
        graph.update();
        float rust=in.readFloat(),actual=tower.power.status;
        if(!(Math.abs(rust-actual)<=0.000001f))CheckForce.mismatch("power",rust,actual);
        rust=in.readFloat();
        actual=battery==null?-1f:battery.power.status*4000f;
        if(!(Math.abs(rust-actual)<=0.00025f))CheckForce.mismatch("battery",rust,actual);
        cases++;
    }
    static void resetGroups(){
        mindustry.gen.Groups.clear();
        Vars.world.resize(40,40).fill();
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"shockwave-power.bin"))))){
            for(int i=0;i<144;i++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing graph data");
        }
        if(CheckForce.errors!=0)throw new AssertionError("shockwave graph mismatches "+CheckForce.errors);
        System.out.printf("OK shockwave power build=%s graphs=%d active=%d%n",Version.buildString(),cases,active);
    }
}
