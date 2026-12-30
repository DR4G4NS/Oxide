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

    static int limits(Path root)throws Exception{
        int ticks=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(root.resolve("miner-limits.bin"))))){
            for(int trial=0;trial<8;trial++){
                var core=arena(40,(34<<16)|34);
                Vars.state.rules.coreIncinerates=in.readBoolean();
                var item=Vars.content.item(1);
                int stock=in.readInt(), amount=in.readInt();
                core.items.set(item,stock);
                Time.time=1000f;
                Time.setInternalTime(1000f);
                var unit=Vars.content.unit(20).create(Team.sharded);
                unit.set(264f,272f);
                unit.id=4000+amount;
                unit.rotation=110f;
                unit.stack.set(item,amount);
                unit.command().command(UnitCommand.mineCommand);
                for(int tick=1;tick<=420;tick++){
                    Time.delta=1f;
                    Time.update();
                    Time.time=1000f+tick;
                    unit.update();
                    var key="limit trial="+trial+" step="+tick;
                    if(in.readInt()!=unit.stack.amount || in.readInt()!=core.items.get(item)
                        || in.readInt()!=(unit.mineTile==null?-1:unit.mineTile.pos())){
                        throw new AssertionError(key+" cargo="+unit.stack.amount+" stock="+core.items.get(item)+" ore="+unit.mineTile);
                    }
                    CheckTerrain.equal(key+" x",in.readFloat(),unit.x);
                    CheckTerrain.equal(key+" y",in.readFloat(),unit.y);
                    ticks++;
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing miner limits");
        }
        return ticks;
    }

    static int controllers(Path root)throws Exception{
        int ticks=0;
        var ore=(34<<16)|34;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(root.resolve("miner-controller.bin"))))){
            for(int trial=0;trial<8;trial++){
                var core=arena(40,ore);
                var rules=Vars.state.rules;
                rules.waves=true;
                rules.defaultTeam=Team.crux;
                rules.waveTeam=Team.sharded;
                rules.coreIncinerates=false;
                var lead=Vars.content.item(1);
                core.items.set(lead,in.readInt());
                Time.time=0;
                Time.setInternalTime(0);
                var unit=Vars.content.unit(20).create(Team.sharded);
                unit.set(264f,272f);
                unit.id=5150;
                unit.rotation=110f;
                unit.stack.set(lead,7);
                if(in.readBoolean())unit.mineTile=Vars.world.tile(ore);
                if(unit.isCommandable())throw new AssertionError("expected a wave unit");
                unit.controller(mindustry.io.TypeIO.readController(arc.util.io.Reads.get(in),unit.controller()));
                if(!unit.isCommandable() || unit.command().currentCommand()!=UnitCommand.mineCommand)
                    throw new AssertionError("missing saved mine command");
                for(int tick=1;tick<=420;tick++){
                    Time.delta=1f;
                    Time.update();
                    Time.time=tick;
                    unit.update();
                    var key="restored miner trial="+trial+" step="+tick;
                    int amount=in.readInt(),stock=in.readInt(),tile=in.readInt();
                    if(amount!=unit.stack.amount || stock!=core.items.get(lead)
                        || tile!=(unit.mineTile==null?-1:unit.mineTile.pos()) || !unit.isCommandable()){
                        throw new AssertionError(key+" expected "+amount+"/"+stock+"/"+tile
                            +" observed "+unit.stack.amount+"/"+core.items.get(lead)+"/"+unit.mineTile);
                    }
                    CheckTerrain.equal(key+" clock",in.readFloat(),unit.mineTimer);
                    CheckTerrain.equal(key+" x",in.readFloat(),unit.x);
                    CheckTerrain.equal(key+" y",in.readFloat(),unit.y);
                    CheckTerrain.equal(key+" angle",in.readFloat(),unit.rotation);
                    CheckTerrain.equal(key+" vx",in.readFloat(),unit.vel.x);
                    CheckTerrain.equal(key+" vy",in.readFloat(),unit.vel.y);
                    ticks++;
                }
                unit.resetController();
                var bytes=new ByteArrayOutputStream();
                mindustry.io.TypeIO.writeController(arc.util.io.Writes.get(new DataOutputStream(bytes)),unit.controller());
                if(unit.isCommandable() || !java.util.Arrays.equals(in.readNBytes(bytes.size()),bytes.toByteArray()))
                    throw new AssertionError("unexpected controller after reset");
            }
            if(in.read()!=-1)throw new AssertionError("trailing miner controllers");
        }
        return ticks;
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
            +" counters="+counters+" extracted="+produced+" deposited="+deposits+" limitTicks="+limits(Path.of(args[0]))
            +" restoredTicks="+controllers(Path.of(args[0])));
    }
}
