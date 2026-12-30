import arc.Events;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.Blocks;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Tick actual mining commands without fixing velocity, rotation or position. */
public final class CheckMinerFlight {
    static int deliveries, produced, deposits, counters;

    static CoreBuild arena(int size, int ore){
        Vars.state=new GameState();
        Vars.state.rules.unitCap=60;
        Vars.world.resize(size,size).fill();
        Vars.world.beginMapLoad();
        for(int y=0;y<size;y++)for(int x=0;x<size;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,(x<<16|y)==ore?168:0,0));
        Vars.world.tile(20,20).setBlock(Blocks.coreShard, Team.sharded, 0);
        var core=(CoreBuild)Vars.world.build(20,20);
        Vars.state.teams.registerCore(core);
        Events.fire(new EventType.WorldLoadEvent());
        Groups.resize(-250,-250,500+size*8,500+size*8);
        core.items.clear();
        core.storageCapacity=core.block.itemCapacity;
        return core;
    }

    static void trace(DataInputStream in) throws Exception{
        int kind=in.readShort(),ore=in.readInt();
        var core=arena(96,ore);
        var item=Vars.content.item(1);
        var sector = mindustry.content.Planets.serpulo.sectors.get(170);
        var deltas = new CheckCampaign.Deltas(sector);
        Time.time=1000f;
        var u=Vars.content.unit(kind).create(Team.sharded);
        u.set(170f,192f);
        u.id=5000+kind;

        u.rotation=110f;
        u.command().command(UnitCommand.mineCommand);
        float clock=1000f;
        for(int tick=1;tick<=2880;tick++){
            Time.delta=in.readFloat();
            clock+=Time.delta;
            Time.update();
            Time.time=clock;
            u.update();
            String key=u.type+" ore="+ore+" tick="+tick;
            int p=in.readInt();
            if(p!=(u.mineTile==null?-1:u.mineTile.pos()))throw new AssertionError(key+" ore Oxide="+p+" JAR="+u.mineTile);
            CheckTerrain.equal(key+" x",in.readFloat(),u.x);
            CheckTerrain.equal(key+" y",in.readFloat(),u.y);
            CheckTerrain.equal(key+" vx",in.readFloat(),u.vel.x);
            CheckTerrain.equal(key+" vy",in.readFloat(),u.vel.y);
            CheckTerrain.equal(key+" rotation",in.readFloat(),u.rotation);
            CheckTerrain.equal(key+" timer",in.readFloat(),u.mineTimer);
            CheckTerrain.equal(key+" lift",in.readFloat(),u.elevation);
            CheckTerrain.equal(key+" carried",in.readInt(),u.stack.item==item?u.stack.amount:0);
            CheckLogicControl.stack(in, u, key);
            CheckTerrain.equal(key+" stock",in.readInt(),core.items.get(item));
            deltas.compare(in,item,key);
            counters+=2;
        }
        deliveries+=core.items.get(item);
        produced+=deltas.produced(item);
        deposits+=deltas.core(item);
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"miner-flight.bin"))))){
            for(int i=0;i<16;i++)trace(in);
            if(in.read()!=-1)throw new AssertionError("trailing mining state");
        }
        CheckArmedMiners.run(args[0]);
        CheckMinerSchedule.run(args[0]);
        CheckWorkerLift.compare(Path.of(args[0]), "miner");
        System.out.println("OK miner flight build="+Version.buildString()+" ticks=46080 delivered="+deliveries
            +" counters="+counters+" extracted="+produced+" deposited="+deposits);
    }
}
