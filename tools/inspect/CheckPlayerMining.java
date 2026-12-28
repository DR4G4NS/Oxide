import arc.struct.Queue;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Planets;
import mindustry.core.*;
import mindustry.entities.units.BuildPlan;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Administration.Config;
import mindustry.world.Tile;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Full remote Unit.update, including progress through retargeting, build
 * plans, ownership changes and the delayed transfer into a moving unit. */
public final class CheckPlayerMining {
    static int cases,ticks,swaps,toCore,pickups,beam,quiet;

    static Player claim(Unit unit,int id) {
        var p=Player.create();
        p.id=id;
        p.name="miner"+id;
        p.team(Team.sharded);
        p.con=new CheckPlayerMotion.Local();
        p.con.player=p;
        p.add();
        p.unit(unit);
        return p;
    }

    static void input(DataInputStream in,Player player,int seq,boolean wall)throws Exception{
        float x=in.readFloat(),y=in.readFloat();
        int pos=in.readInt(),site=in.readInt();
        var ore=pos==-1?null:Vars.world.tile(pos);
        boolean building=in.readBoolean();
        var plans=new Queue<BuildPlan>();
        if(site!=-1)plans.add(new BuildPlan(site>>16,(short)site,0,Vars.content.block(wall?237:218)));
        player.con.lastReceivedClientTime=Time.millis()-3000;
        NetServer.clientSnapshot(player,seq,player.unit().id,false,x,y,x,y,90,90,0,0,ore,
            false,false,false,building,null,0,plans,0,0,144,144);
        player.unit().snapSync();
    }

    static void run(DataInputStream in)throws Exception{
        boolean managed=in.readBoolean();
        int kind=in.readShort();
        boolean avatar=in.readBoolean();
        int id=in.readInt(),max=in.readInt();
        var item=Vars.content.item(in.readShort());
        var second=Vars.content.item(in.readShort());
        boolean wall=Vars.content.unit(kind).mineWalls;
        int block=wall?kind-58+342:kind>=35&&kind<=37?kind-35+339:339;
        CheckForce.seen.clear();
        Groups.clear();
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        Vars.state=new GameState();
        Vars.state.set(GameState.State.playing);
        var rules=Vars.state.rules;
        rules.unitCap=60;
        rules.waves=false;
        rules.enemyCoreBuildRadius=0;
        rules.planet=wall?Planets.erekir:Planets.serpulo;
        var deltas=managed?new CheckCampaign.Deltas(rules.planet.sectors.get(wall?10:170)):null;
        rules.env=rules.planet.defaultEnv;
        rules.coreIncinerates=false;
        Vars.indexer=new BlockIndexer();
        for(int y=0;y<144;y++)for(int x=0;x<144;x++){
            int ore=(x==31&&y==20 || x==86&&y==80)?(wall?177:167)
                :x==85&&y==84?(wall?179:168):0;
            Vars.world.tiles.set(x,y,new Tile(x,y,33,ore,wall&&ore!=0?80:0));
        }
        var base=Vars.world.tile(20,20);
        var team=Team.sharded;
        base.setBlock(Vars.content.block(block),team,0);
        var core=(CoreBuild)base.build;
        Vars.state.teams.registerCore(core);
        Vars.indexer.addIndex(base);
        core.items.clear();
        core.storageCapacity=core.block.itemCapacity;
        if(max!=core.storageCapacity)throw new AssertionError("capacity "+max+"/"+core.storageCapacity);
        var u=Vars.content.unit(kind).create(team);
        u.id=id;
        u.spawnedByCore=avatar;
        u.set(200,160);
        u.add();
        var p=claim(u,7);
        Groups.unit.updatePhysics();
        Vars.state.teams.updateTeamStats();
        if(u.getMineResult(Vars.world.tile(31,20))!=item || u.getMineResult(Vars.world.tile(85,84))!=second)
            throw new AssertionError("ore selection for "+u.type);
        int held=0;
        for(int tick=1;tick<=960;tick++){
            CheckForce.label=u.type+" avatar="+avatar+" tick="+tick;
            Time.delta=in.readFloat();
            rules.unitMineSpeedMultiplier=in.readFloat();
            rules.teams.get(team).unitMineSpeedMultiplier=in.readFloat();
            int stock=in.readInt();
            if(stock>=0)core.items.set(item,stock);
            boolean swap=in.readBoolean(),send=in.readBoolean();
            Time.update();
            Vars.state.updateId++;
            if(swap){
                p.clearUnit();
                int next=p.id+1;
                p.remove();
                p=claim(u,next);
                swaps++;
            }
            if(send)input(in,p,tick,wall);
            if(!u.isRemote())throw new AssertionError("expected remote miner");
            int before=core.items.get(item);
            u.update();
            CheckForce.same("tile",in.readInt(),u.mineTile==null?-1:u.mineTile.pos());
            CheckForce.same("timer",in.readFloat(),u.mineTimer);
            CheckForce.same("held item",in.readShort(),u.stack.amount==0?-1:u.stack.item.id);
            CheckForce.same("amount",in.readInt(),u.stack.amount);
            CheckForce.same("stock",in.readInt(),core.items.get(item));
            CheckForce.same("secondary stock",in.readInt(),core.items.get(second));
            if(deltas!=null){
                CheckForce.same("mine raw",in.readInt(),deltas.produced(item));
                CheckForce.same("mine net",in.readInt(),deltas.core(item));
                CheckForce.same("secondary raw",in.readInt(),deltas.produced(second));
                CheckForce.same("secondary net",in.readInt(),deltas.core(second));
            }
            toCore+=core.items.get(item)-before;
            pickups+=Math.max(0,u.stack.amount-held);
            if(u.mineTile!=null)beam++;
            if(!send && core.items.get(item)!=before)quiet++;
            held=u.stack.amount;
            ticks++;
        }
        p.clearUnit();
        cases++;
    }

    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        Vars.netServer=new NetServer();
        Config.strict.set(false);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"player-ore.bin"))))){
            while(in.available()>0)run(in);
        }
        if(CheckForce.errors!=0)throw new AssertionError("player mining mismatches "+CheckForce.errors);
        System.out.printf("OK player mining build=%s cases=%d ticks=%d changes=%d toCore=%d pickups=%d beam=%d quiet=%d sectorDeltas=%d%n",
            Version.buildString(),cases,ticks,swaps,toCore,pickups,beam,quiet,ticks*2);
    }
}
