import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.WaveSpawner;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.logic.GlobalVars;
import mindustry.world.Tile;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;
import mindustry.world.blocks.sandbox.ItemSource.ItemSourceBuild;

/** Drive the real game clock, including Logic.updateEntities, across hot editor changes. */
public final class CheckEditorTick {
    static int tick,errors;
    static final Set<String> details=new LinkedHashSet<>();
    static void check(String name,float rust,float official){
        if(rust==official)return;
        errors++;
        if(details.add(name))System.err.println(name+" tick="+tick+" Rust="+rust+" JAR="+official);
    }

    static Building place(int x,int y,int block){
        var t=Vars.world.tile(x,y);
        t.setBlock(Vars.content.block(block),Team.sharded,0);
        Vars.indexer.addIndex(t);
        return t.build;
    }

    static void init()throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Core.graphics=new arc.mock.MockGraphics(){public float getDeltaTime(){return 1/60f;}};
        Core.files=new arc.mock.MockFiles();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Vars.collisions=new EntityCollisions();
        Vars.fogControl=new FogControl();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Vars.universe=new Universe();
        Vars.spawner=new WaveSpawner();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        Vars.netClient=new NetClient();
        Vars.player=null;
        Vars.netServer=new NetServer();
        Vars.logic=new Logic();
        Groups.resize(-200,-200,720,720);
        Time.clear();
        Time.setInternalTime(0);
        Time.time=0;
        Time.delta=1;
        Time.setDeltaProvider(()->1f);
        Vars.state.set(GameState.State.playing);
        Vars.state.wave=3;
        Vars.state.wavetime=900;
        var r=Vars.state.rules;
        r.canGameOver=false;
        r.waves=true;
        r.waveTimer=true;
        r.winWave=0;
        r.waitEnemies=false;
        r.editor=false;
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
    }

    public static void main(String[] args)throws Exception{
        init();
        var core=place(20,20,339);
        var source=(ItemSourceBuild)place(9,10,412);
        var container=place(10,10,345);
        var power=place(24,8,410);
        var battery=place(25,8,306);
        var logic=(LogicBuild)place(26,25,443);
        for(var b:List.of(core,source,container,power,battery,logic))b.updateProximity();
        source.outputItem=Items.copper;
        logic.updateCode("op add counter counter 1\nend");
        CheckPathfinder.pack();

        var bot=UnitTypes.dagger.spawn(Team.sharded,64,240);
        var piloted=UnitTypes.dagger.spawn(Team.sharded,144,240);
        var player=Player.create();
        player.team(Team.sharded);
        player.add();
        player.unit(piloted);
        for(var u:List.of(bot,piloted))u.apply(StatusEffects.slow,900);
        Bullet shot=null;
        Unit stray=null;
        int editing=0,live=0;
        try(var in=new DataInputStream(Files.newInputStream(Path.of(args[0],"editor.bin")))){
            for(tick=1;tick<=480;tick++){
                boolean editor=in.readBoolean();
                Vars.state.rules.editor=editor;
                if(editor)editing++;
                if(tick==1 || tick==120 || tick==384)
                    shot=Vars.content.bullet(113).create(null,Team.sharded,40,32,0,9,1,1,null);
                if(tick==3){
                    stray=UnitTypes.alpha.create(Team.sharded);
                    stray.set(144,208);
                    stray.spawnedByCore=true;
                    stray.add();
                }
                Vars.logic.update();
                check("timer",in.readFloat(),Vars.state.wavetime);
                check("autonomous",in.readFloat(),bot.getDuration(StatusEffects.slow));
                check("possessed",in.readFloat(),piloted.getDuration(StatusEffects.slow));
                check("orphan",in.readBoolean()?1:0,stray!=null && stray.isAdded()?1:0);
                check("stock",in.readInt(),container.items.get(Items.copper));
                check("charge",in.readFloat(),battery.power.status*battery.block.consPower.capacity);
                check("instructions",in.readInt(),logic.executor.optionalVar("counter").numi());
                check("lifetime",in.readFloat(),shot.isAdded()?shot.lifetime-shot.time:-1);
                if(shot.isAdded())live++;
            }
            if(in.read()!=-1 || errors!=0 || editing!=312 || live<360 || !piloted.isPlayer() || bot.isPlayer())
                throw new AssertionError("editor mismatch="+errors+" active="+(480-editing)+" live="+live);
        }
        System.out.println("OK editor clock build="+Version.buildString()+" ticks=480 editing="+editing+" readings=3840 live="+live);
    }
}
