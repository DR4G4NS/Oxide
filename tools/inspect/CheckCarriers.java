import arc.Core;
import arc.math.geom.Vec2;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.UnitCommand;
import mindustry.ai.types.CommandAI;
import mindustry.async.PhysicsProcess;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.UnitPayload;

/** Compare all five commandable payload aircraft in real controller updates. */
public final class CheckCarriers {
    static int loaded,released,ticks,poses;
    static void trace(DataInputStream in)throws Exception{
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Groups.init();
        Groups.resize(-250,-250,820,820);
        Vars.unitPhysics=new PhysicsProcess();
        int kind=in.readShort(),id=in.readInt(),command=in.readByte();
        float dest=in.readFloat();
        var u=Vars.content.unit(kind).create(Team.sharded);
        u.set(76f,150f);
        u.rotation=15f;
        u.id=id;
        var ai=u.command();
        var pay=(Payloadc)u;
        ai.command(switch(command){
            case 6 -> UnitCommand.loadUnitsCommand;
            case 7 -> UnitCommand.loadBlocksCommand;
            case 8 -> UnitCommand.unloadPayloadCommand;
            case 9 -> UnitCommand.loopPayloadCommand;
            default -> throw new AssertionError();
        });
        if(ai.command.id!=command)throw new AssertionError("failed to assign "+command);
        if(command==9){
            ai.commandPosition(new Vec2(76f,150f));
            ai.commandQueue.add(new Vec2(dest,167f));
        }else{
            ai.commandPosition(new Vec2(dest,167f));
        }
        if(command==8){
            for(int i=0;i<3;i++)pay.addPayload(new UnitPayload(Vars.content.unit(0).create(Team.sharded)));
        }
        var timer=CommandAI.class.getDeclaredField("payloadPickupCooldown");
        timer.setAccessible(true);
        float clock=1000f;
        for(int tick=0;tick<960;tick++){
            int add=in.readByte();
            for(int i=0;i<add;i++){
                var p=Vars.content.unit(0).create(Team.sharded);
                p.set(76f+i*2f,150f-i);
                p.add();
            }
            Time.delta=in.readFloat();
            clock+=Time.delta;
            Time.update();
            Time.time=clock;
            Vars.state.teams.updateTeamStats();
            int before=pay.payloads().size;
            arc.math.Mathf.rand.setSeed(10500+tick);
            u.update();
            String key=u.type+" command="+command+" dest="+dest+" tick="+tick;
            CheckTerrain.equal(key+" x",in.readFloat(),u.x);
            CheckTerrain.equal(key+" y",in.readFloat(),u.y);
            CheckTerrain.equal(key+" vx",in.readFloat(),u.vel.x);
            CheckTerrain.equal(key+" vy",in.readFloat(),u.vel.y);
            CheckTerrain.equal(key+" rotation",in.readFloat(),u.rotation);
            CheckTerrain.equal(key+" target x",in.readFloat(),ai.targetPos==null?-1f:ai.targetPos.x);
            CheckTerrain.equal(key+" target y",in.readFloat(),ai.targetPos==null?-1f:ai.targetPos.y);
            CheckTerrain.equal(key+" cooldown",in.readFloat(),Math.max(0f,timer.getFloat(ai)));
            int onboard=pay.payloads().size;
            CheckTerrain.equal(key+" passengers",in.readInt(),onboard);
            CheckTerrain.equal(key+" queue",in.readInt(),ai.commandQueue.size);
            for(var payload:pay.payloads()){
                var p=((UnitPayload)payload).unit;
                CheckTerrain.equal(key+" carried x",in.readFloat(),p.x);
                CheckTerrain.equal(key+" carried y",in.readFloat(),p.y);
                CheckTerrain.equal(key+" carried angle",in.readFloat(),p.rotation);
                poses++;
            }
            CheckTerrain.equal(key+" active",in.readInt(),Groups.unit.size());
            var passengers=new java.util.ArrayList<Unit>();
            Groups.unit.each(p->passengers.add(p));
            passengers.sort(java.util.Comparator.comparingDouble((Unit p)->p.x).thenComparingDouble(p->p.y));
            for(var p:passengers){
                CheckTerrain.equal(key+" passenger x",in.readFloat(),p.x);
                CheckTerrain.equal(key+" passenger y",in.readFloat(),p.y);
            }
            loaded+=Math.max(0,onboard-before);
            released+=Math.max(0,before-onboard);
            ticks++;
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Vars.collisions=new EntityCollisions();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        CheckPathfinder.pack();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"carriers.bin"))))){
            while(in.available()>0)trace(in);
        }
        CheckArmedCargo.run(args[0]);
        CheckCargoResume.run(args[0]);
        CheckBoarding.run(args[0]);
        System.out.println("OK carrier routes build="+Version.buildString()+" ticks="+ticks+" loaded="+loaded+" released="+released+" poses="+poses);
    }
}
