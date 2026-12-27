import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.content.UnitTypes;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.power.PowerGraph;
import mindustry.world.blocks.units.RepairTurret.RepairPointBuild;
import mindustry.world.blocks.units.RepairTower.RepairTowerBuild;

/** Compare predicted coverage and battery debits for idle and loaded
 * stations. The previous building pass has already selected its targets. */
public final class CheckStationPower {
    static int graphs,active;

    static Building place(int x,int id){
        var tile=Vars.world.tile(x,20);
        tile.setBlock(Vars.content.block(id),Team.sharded,0);
        return tile.build;
    }

    static void sample(DataInputStream in)throws Exception{
        Groups.clear();
        Vars.world.resize(40,40).fill();
        var station=place(20,in.readShort());
        int mode=in.readUnsignedByte();
        float scale=in.readFloat();
        Time.delta=in.readFloat();
        boolean solar=in.readBoolean();
        int cell=in.readUnsignedByte();
        var gas=Vars.content.liquid(in.readShort());
        float amount=in.readFloat();
        CheckForce.label=station.block.name+" graph="+graphs+" mode="+mode+" battery="+cell;
        CheckForce.seen.clear();
        Team.sharded.rules().cheat=mode==5;
        if(scale!=1f)station.applyBoost(scale,50f);
        station.enabled=mode!=3;
        if(station.liquids!=null)station.liquids.add(gas,amount);
        if(mode!=2 && mode!=4){
            var u=UnitTypes.dagger.create(Team.sharded);
            u.health=1;
            if(station instanceof RepairPointBuild gun)gun.target=u;
            else ((RepairTowerBuild)station).targets.add(u);
        }
        var graph=new PowerGraph(true);
        graph.add(station);
        if(solar){
            var panel=place(19,Blocks.solarPanel.id);
            panel.updateTile();
            graph.add(panel);
        }
        Building battery=null;
        if(cell>0){
            battery=place(20+station.block.size,Blocks.battery.id);
            battery.power.status=cell==2?1375f/4000f:0f;
            graph.add(battery);
        }
        station.updateConsumption();
        float demand=graph.getPowerNeeded();
        CheckForce.same("demand",in.readFloat(),demand);
        if(demand>0f)active++;
        graph.update();
        float rust=in.readFloat(),actual=station.power.status;
        if(!(Math.abs(rust-actual)<=1e-6f))CheckForce.mismatch("power",rust,actual);
        rust=in.readFloat();
        actual=battery==null?-1f:battery.power.status*4000f;
        if(!(Math.abs(rust-actual)<=0.00025f))CheckForce.mismatch("battery",rust,actual);
        graphs++;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"station-power.bin"))))){
            for(int i=0;i<576;i++)sample(in);
            if(in.read()!=-1)throw new AssertionError("trailing power data");
        }
        if(CheckForce.errors!=0)throw new AssertionError("repair network mismatches "+CheckForce.errors);
        System.out.printf("OK station power build=%s graphs=%d active=%d%n",Version.buildString(),graphs,active);
    }
}
