import arc.Events;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.entities.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Compare movement across overlapping hazards, including swap removal
 * of the first actor and the second joint pulse 40 ticks later. */
public final class CheckSurfaceTurns {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int cases,ticks,wet,burning,damaged,active;

    static void replay(DataInputStream in)throws Exception{
        String order=in.readUTF();
        int kind=in.readShort();
        Groups.clear();
        Vars.state=new GameState();
        Vars.state.rules.waves=false;
        Vars.state.rules.pvp=true;
        Vars.state.rules.unitCap=100;
        Vars.indexer=new BlockIndexer();
        Vars.world.resize(40,40);
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Events.fire(new EventType.WorldLoadEvent());
        Groups.resize(-48,-48,416,416);
        Time.clear();
        Time.setInternalTime(240);
        Time.time=240;
        Time.delta=1;
        var cell=Vars.world.tile(16,16);
        var u=Vars.content.unit(kind).create(Team.sharded);
        u.id=in.readInt();
        u.set(128,128);
        u.rotation=0;
        u.add();
        u.shield=6;
        for(char actor:order.toCharArray())switch(actor){
            case 'w' -> Puddles.deposit(cell,Liquids.water,45);
            case 'x' -> Puddles.deposit(Vars.world.tile(16,21),Liquids.water,0.001f);
            case 'f' -> {
                Fires.create(cell);
                var timer=Fire.class.getDeclaredField("damageTimer");
                timer.setAccessible(true);
                timer.setFloat(Fires.get(cell),39);
            }
            case 'r' -> Weathers.rain.create(1,240);
            default -> throw new AssertionError(order);
        }
        String[] keys={"health","shield","wet","fire","speed","clock","water"};
        for(int tick=0;tick<48;tick++){
            u.set(in.readFloat(),128);
            u.vel.set(in.readFloat(),0);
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
            var fire=Fires.get(cell);
            var puddle=Puddles.get(cell);
            float rain=u.getDuration(StatusEffects.wet),burn=u.getDuration(StatusEffects.burning);
            if(rain>0)wet++;
            if(burn>0)burning++;
            if(u.shield<6)damaged++;
            if(fire!=null&&fire.time>0)active++;
            int i=0;
            for(float sample:new float[]{u.health,u.shield,rain,burn,u.speedMultiplier(),
                    fire==null?-1:fire.time,puddle==null?-1:puddle.amount}){
                String key=keys[i++];
                float rust=in.readFloat();
                if(Float.floatToIntBits(sample)!=Float.floatToIntBits(rust) && errors.merge(order+"."+key,1,Integer::sum)==1)
                    System.err.println(order+" "+u.type+" tick="+tick+" "+key+" jar="+sample+" oxide="+rust);
            }
            int live=0;
            for(var actor:Groups.all){
                if(actor instanceof Puddle)live=4*live+1;
                if(actor instanceof Fire)live=4*live+2;
                if(actor instanceof WeatherState)live=4*live+3;
            }
            if(live!=in.readUnsignedByte())errors.merge(order+".entities",1,Integer::sum);
        }
        cases++;
    }

    public static void main(String[] args)throws Exception{
        CheckBuilderOrders.setup();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"surface-turns.bin"))))){
            for(int n=0;n<120;n++)replay(in);
            if(in.read()!=-1)throw new AssertionError("trailing surface turns");
        }
        if(!errors.isEmpty())throw new AssertionError(errors);
        System.out.println("OK surface turns build="+Version.buildString()+" cases="+cases+" ticks="+ticks+
            " wet="+wet+" burning="+burning+" damaged="+damaged+" fires="+active);
    }
}
