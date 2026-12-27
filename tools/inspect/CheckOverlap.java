import arc.Events;
import arc.util.Time;
import java.io.*;
import java.lang.reflect.Field;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.StatusEffects;
import mindustry.core.*;
import mindustry.entities.abilities.*;
import mindustry.entities.units.AIController;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Compare every field and recipient after complete unit updates in the
 * specified group order. Only movement and external damage are scripted. */
public final class CheckOverlap {
    static int layouts,ticks,bodies,healed,shielded,boosted,reloads,clocks,repairs;
    static final class Actor {
        final Unit unit;
        final Ability field;
        final Field[] timers;
        float hp, shield;

        Actor(DataInputStream in)throws Exception{
            int id=in.readInt();
            var type=Vars.content.unit(in.readShort());
            unit=type.create(Team.get(in.readUnsignedByte()));
            unit.id=id;
            unit.controller(new AIController(){
                @Override public void updateUnit(){}
            });
            unit.set(160,160);
            unit.add();
            int slot=in.readShort();
            field=slot<0?null:unit.abilities[slot];
            String[] keys=field==null?new String[0]:field instanceof RepairFieldAbility?
                new String[]{"healTimer","downTimer","healthMissing","healthChange"}:new String[]{"timer"};
            timers=new Field[keys.length];
            for(int i=0;i<keys.length;i++)timers[i]=CheckFields.clock(
                field instanceof RepairFieldAbility?RepairFieldAbility.class:
                field instanceof ShieldRegenFieldAbility?ShieldRegenFieldAbility.class:StatusFieldAbility.class,keys[i]);
        }
        void move(DataInputStream in)throws Exception{
            unit.set(in.readFloat(),in.readFloat());
            unit.vel.setZero();
            unit.health=hp=Math.max(1f,unit.health-in.readFloat());
            float s=in.readFloat();
            if(s>=0)unit.shield=s;
            shield=unit.shield;
        }
        void check(DataInputStream in,int tick)throws Exception{
            CheckForce.label="layout="+layouts+" "+unit.type+" id="+unit.id+" tick="+tick;
            float over=unit.getDuration(StatusEffects.overclock);
            CheckForce.same("health",in.readFloat(),unit.health);
            CheckForce.same("shield",in.readFloat(),unit.shield);
            CheckForce.same("overclock",in.readFloat(),over);
            CheckForce.same("speed",in.readFloat(),unit.speedMultiplier);
            CheckForce.same("reload",in.readFloat(),unit.reloadMultiplier);
            CheckForce.same("damage",in.readFloat(),unit.damageMultiplier);
            for(var f:timers)CheckForce.same(f.getName(),in.readFloat(),f.getFloat(field));
            bodies++;
            if(unit.health>hp)healed++;
            if(unit.shield>shield)shielded++;
            if(over>0)boosted++;
            if(unit.reloadMultiplier!=1)reloads++;
            if(field!=null)clocks++;
            if(field instanceof RepairFieldAbility)repairs++;
        }
    }

    static void run(DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        CheckForce.seen.clear();
        Vars.state=new GameState();
        Vars.state.set(GameState.State.playing);
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=false;
        Vars.world.resize(40,40).fill();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,26,0,0));
        Events.fire(new EventType.WorldLoadEvent());
        Groups.resize(-48,-48,416,416);
        Actor[] actors=new Actor[in.readUnsignedByte()];
        for(int i=0;i<actors.length;i++)actors[i]=new Actor(in);
        for(int tick=1;tick<=1440;tick++){
            Time.delta=in.readFloat();
            Time.update();
            Vars.state.updateId++;
            for(var actor:actors)actor.move(in);
            Vars.state.teams.updateTeamStats();
            for(var actor:actors)actor.unit.update();
            for(var actor:actors)actor.check(in,tick);
            ticks++;
        }
        layouts++;
    }

    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(
            Files.newInputStream(Path.of(args[0],"overlap-"+Version.buildString()+".bin"))))){
            while(in.available()>0)run(in);
        }
        if(CheckForce.errors!=0)throw new AssertionError("overlap mismatches "+CheckForce.errors);
        System.out.printf("OK overlapping fields build=%s layouts=%d ticks=%d bodies=%d healed=%d shielded=%d boosted=%d reloads=%d clocks=%d repairs=%d%n",
            Version.buildString(),layouts,ticks,bodies,healed,shielded,boosted,reloads,clocks,repairs);
    }
}
