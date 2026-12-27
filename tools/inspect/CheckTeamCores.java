import arc.Core;
import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.Planets;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Compare the team-rule pass of Logic.update in a loaded world. Suppress
 * the later entity update so that the new units stay at their spawn points. */
public final class CheckTeamCores {
    static int cases, ticks, checked, stocks, packets;
    static String context;
    static void check(String key, double rust, double jar){
        if(rust!=jar)throw new AssertionError(context+" "+key+" Rust="+rust+" JAR="+jar);
    }
    static void run(DataInputStream input)throws Exception{
        int mode=input.readInt(), main=input.readShort(), steps=input.readInt();
        int seed=input.readInt();
        Groups.clear();
        Time.clear();
        Time.setInternalTime(0);
        Time.time=0;
        Time.delta=1;
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.state.set(GameState.State.playing);
        var rules=Vars.state.rules;
        rules.canGameOver=false;
        rules.attackMode=true;
        rules.editor=input.readBoolean();
        rules.pvp=input.readBoolean();
        rules.coreIncinerates=input.readBoolean();
        rules.planet=switch(input.readByte()){
            case 0 -> Planets.serpulo;
            case 1 -> Planets.erekir;
            default -> Planets.sun;
        };
        Team team=Team.get(input.readUnsignedByte());
        var flags=team.rules();
        flags.fillItems=input.readBoolean();
        flags.aiCoreSpawn=input.readBoolean();
        flags.buildAi=input.readBoolean();
        flags.prebuildAi=input.readBoolean();
        flags.rtsAi=input.readBoolean();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        for(int i=0;i<2;i++){
            var tile=Vars.world.tile(input.readInt());
            tile.setBlock(Vars.content.block(input.readShort()),team,0);
            tile.build.onProximityUpdate();
            Vars.indexer.addIndex(tile);
        }
        // A pending blueprint keeps base layout selection separate.
        team.data().plans.add(new Teams.BlockPlan(30,30,(short)0,Vars.content.block(217),null));
        for(var item:Vars.content.items())team.core().items.set(item,30+item.id);
        CheckPathfinder.pack();
        Mathf.rand.setSeed(seed);
        for(int tick=1;tick<=steps;tick++){
            context="mode="+mode+" core="+main+" tick="+tick;
            if(tick==17 || tick==500){
                var lost=Groups.unit.find(u -> u.flag!=0);
                if(lost!=null)lost.remove();
            }
            if(tick==3 || tick==38 || tick==375){
                for(var item:Vars.content.items())team.core().items.set(item,42+item.id);
            }
            Vars.logic.update();
            check("time",tick,Time.time);
            if(input.readBoolean()){
                for(var item:Vars.content.items()){
                    check(item.name, input.readInt(),team.core().items.get(item));
                    stocks++;
                }
            }
            check("units",input.readInt(),Groups.unit.size());
            for(var u:Groups.unit){
                check("kind",input.readShort(),u.type.id);
                check("x",input.readFloat(),u.x);
                check("y",input.readFloat(),u.y);
                check("rotation",input.readFloat(),u.rotation);
                check("flag",input.readDouble(),u.flag);
                check("controller",input.readBoolean()?1:0,u.controller() instanceof mindustry.ai.types.CommandAI?1:0);
                checked++;
            }
            if(input.readLong()!=Mathf.rand.getState(0) || input.readLong()!=Mathf.rand.getState(1)){
                throw new AssertionError(context+" random stream");
            }
            ticks++;
        }
        Groups.clear();
        int count=input.readInt();
        for(int i=0;i<count;i++){
            int size=input.readInt();
            var packet=new DataInputStream(new ByteArrayInputStream(input.readNBytes(size)));
            packet.mark(size);
            int id=packet.readInt();
            packet.reset();
            Vars.netClient.clearRemovedEntity(id);
            mindustry.io.TypeIO.readUnitContainer(arc.util.io.Reads.get(packet));
            check("remaining bytes",packet.available(),0);
            var u=Groups.unit.getByID(id);
            var core=(mindustry.world.blocks.storage.CoreBlock.CoreBuild)Vars.world.build((int)u.flag);
            check("spawn kind",u.type.id, ((mindustry.world.blocks.storage.CoreBlock)core.block).unitType.id);
            check("team",u.team.id,team.id);
            check("spawn x",u.x,core.x);
            check("spawn y",u.y,core.y);
            check("spawn rotation",u.rotation,0);
            packets++;
        }
        cases++;
    }
    static int joins,reloads;
    static void assignment(DataInputStream input)throws Exception{
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        var rules=Vars.state.rules;
        int seed=input.readInt();
        rules.pvp=input.readBoolean();
        rules.waves=input.readBoolean();
        rules.defaultTeam=Team.get(input.readUnsignedByte());
        rules.waveTeam=Team.get(input.readUnsignedByte());
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        int n=input.readUnsignedByte();
        for(int i=0;i<n;i++){
            var team=Team.get(input.readUnsignedByte());
            team.rules().protectCores=input.readBoolean();
            var tile=Vars.world.tile(i*8+5,8);
            tile.setBlock(Vars.content.block(339),team);
            tile.build.onProximityUpdate();
            Vars.indexer.addIndex(tile);
        }
        context="assignment seed="+seed+" case="+joins/12;
        Mathf.rand.setSeed(seed);
        for(int i=1;i<=12;i++){
            var player=Player.create();
            player.id=i;
            player.team(Vars.netServer.assignTeam(player));
            check("joining "+i,input.readUnsignedByte(),player.team().id);
            player.add();
            joins++;
        }
        Groups.player.getByID(2).remove();
        Groups.player.getByID(6).remove();
        rules.pvp=input.readBoolean();
        rules.defaultTeam=Team.get(7);
        rules.waves=!rules.waves;
        var list=Groups.player.copy();
        for(var player:list){
            check("group slot",input.readUnsignedByte(),player.id);
            player.reset();
            if(rules.pvp)player.team(Vars.netServer.assignTeam(player,list));
            check("reload "+player.id,input.readUnsignedByte(),player.team().id);
            reloads++;
        }
        if(input.readLong()!=Mathf.rand.getState(0)||input.readLong()!=Mathf.rand.getState(1))
            throw new AssertionError(context+" RNG state after team choices");
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Core.graphics=new arc.mock.MockGraphics(){public float getDeltaTime(){return 1/60f;}};
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Vars.collisions=new mindustry.entities.EntityCollisions();
        Vars.fogControl=new FogControl();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Vars.universe=new Universe();
        Vars.spawner=new WaveSpawner();
        Vars.logicVars=new mindustry.logic.GlobalVars(){public void update(){}};
        Vars.netClient=new NetClient();
        Vars.logic=new Logic(){protected void updateEntities(){}};
        Groups.resize(-200,-200,720,720);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"team-cores.bin"))))){
            while(in.available()>0)run(in);
        }
        Vars.netServer=new NetServer();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"assignment.bin"))))){
            while(in.available()>0)assignment(in);
        }
        if(cases==0 || checked==0 || stocks==0)throw new AssertionError("empty trace");
        System.out.println("OK team rules build="+Version.buildString()+" cases="+cases+" ticks="+ticks+" units="+checked+" stocks="+stocks+" packets="+packets+" joins="+joins+" reloads="+reloads);
    }
}
