import arc.Events;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.StatusEffects;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.power.PowerGenerator.GeneratorBuild;

/** Observe the same weather front from a moving unit and a solar panel. */
public final class CheckWeatherTurns {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int cases,ticks,moved,wet,spores,shade;

    static void replay(DataInputStream in,int weather,int kind)throws Exception{
        Groups.clear();
        Vars.state=new GameState();
        Vars.state.rules.waves=false;
        Vars.state.rules.pvp=true;
        Vars.state.rules.unitCap=100;
        Vars.state.rules.lighting=false;
        Vars.indexer=new BlockIndexer();
        Vars.world.resize(40,40);
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Events.fire(new EventType.WorldLoadEvent());
        Groups.resize(-48,-48,416,416);
        Time.clear();
        Time.setInternalTime(240);
        Time.time=240;
        Time.delta=1;
        var cell=Vars.world.tile(8,8);
        cell.setBlock(Vars.content.block(313),Team.sharded,0);
        var panel=(GeneratorBuild)cell.build;
        var u=Vars.content.unit(kind).create(Team.sharded);
        u.id=in.readInt();
        u.set(128,128);
        u.rotation=0;
        u.add();
        var type=Vars.content.weathers().get(weather);
        var state=type.create(1,120);
        state.windVector.set(0.8f,-0.6f);
        state.opacity=0.625f;
        String[] keys={"x","y","vx","vy","wet","spores","speed","drag","solar"};
        for(int tick=1;tick<=128;tick++){
            u.set(128,128);
            u.vel.setZero();
            u.updateLastPosition();
            Time.update();
            Vars.state.tick=Time.time;
            Vars.state.updateId=++ticks;
            Vars.state.teams.updateTeamStats();
            Vars.state.envAttrs.clear();
            Vars.state.envAttrs.add(Vars.state.rules.attributes);
            Groups.weather.each(s->Vars.state.envAttrs.add(s.weather.attrs,s.opacity));
            Groups.bullet.updatePhysics();
            Groups.unit.updatePhysics();
            Groups.all.update();
            Groups.unit.update();
            Groups.powerGraph.update();
            Groups.build.update();
            float rain=u.getDuration(StatusEffects.wet),spore=u.getDuration(StatusEffects.sporeSlowed);
            if(u.x!=128)moved++;
            if(rain>0)wet++;
            if(spore>0)spores++;
            if(panel.productionEfficiency<1)shade++;
            int i=0;
            for(float observed:new float[]{u.x,u.y,u.vel.x,u.vel.y,rain,spore,u.speedMultiplier(),
                    u.dragMultiplier(),panel.productionEfficiency}){
                String key=keys[i++];
                float rust=in.readFloat();
                if(!(Math.abs(rust-observed)<0.000001f) && errors.merge(key,1,Integer::sum)<=2)
                    System.err.println(type+" "+u.type+" tick="+tick+" "+key+" jar="+observed+" oxide="+rust);
            }
            if(type.isActive()!=in.readBoolean())errors.merge("active",1,Integer::sum);
        }
        cases++;
    }

    public static void main(String[] args)throws Exception{
        CheckBuilderOrders.setup();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"weather-turns.bin"))))){
            for(int w=0;w<6;w++)for(int kind:new int[]{0,11,15})replay(in,w,kind);
            if(in.read()!=-1)throw new AssertionError("trailing weather turns");
        }
        if(!errors.isEmpty())throw new AssertionError(errors);
        System.out.println("OK weather turns build="+Version.buildString()+" cases="+cases+" ticks="+ticks+
            " moved="+moved+" wet="+wet+" spores="+spores+" shade="+shade);
    }
}
