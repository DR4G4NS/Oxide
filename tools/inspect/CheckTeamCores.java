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
        if(cases==0 || checked==0 || stocks==0)throw new AssertionError("empty trace");
        System.out.println("OK team rules build="+Version.buildString()+" cases="+cases+" ticks="+ticks+" units="+checked+" stocks="+stocks+" packets="+packets);
    }
}
