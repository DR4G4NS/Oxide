import arc.Events;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.StatusEffects;
import mindustry.core.Version;
import mindustry.entities.abilities.EnergyFieldAbility;
import mindustry.game.EventType;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Compare suppression timing, mixed energy targeting and intervening absorbers. */
public final class CheckArea {
    static int suppressed,pulses,targets,builds;

    static Building[] setup(DataInputStream in)throws Exception{
        Vars.world.resize(40,40).fill();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Events.fire(new EventType.WorldLoadEvent());
        Groups.resize(-48,-48,416,416);
        var buildings=new Building[in.readUnsignedByte()];
        for(int i=0;i<buildings.length;i++){
            var tile=Vars.world.tile(in.readInt());
            tile.setBlock(Vars.content.block(in.readShort()),Team.get(in.readUnsignedByte()),0);
            Vars.indexer.addIndex(tile);
            buildings[i]=tile.build;
        }
        Time.time=240f;
        return buildings;
    }

    static void suppression(DataInputStream in)throws Exception{
        var buildings=setup(in);
        Unit[] emitters=new Unit[3];
        int j=0;
        for(int kind:new int[]{34,52,54})emitters[j++]=Vars.content.unit(kind).create(Team.sharded);
        for(int tick=1;tick<=2700;tick++){
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            for(var u:emitters){
                if(!in.readBoolean())continue;
                u.set(in.readFloat(),in.readFloat());
                u.rotation=in.readFloat();
                for(var a:u.abilities)a.update(u);
            }
            for(var b:buildings){
                String key="suppression "+b.block+" tick="+tick;
                if(in.readBoolean()!=b.isHealSuppressed())throw new AssertionError(key+" state");
                if(b.isHealSuppressed())suppressed++;
                float remaining=b.healSuppressionTime-Time.time;
                CheckTerrain.equal(key,in.readFloat(),remaining<0?-1f:remaining);
                builds++;
            }
        }
    }

    static void energy(DataInputStream in)throws Exception{
        var buildings=setup(in);
        // Suppression stops the projector itself. Aegires uses Healthc.heal.
        buildings[1].applyHealSuppression(10000f,arc.graphics.Color.white);
        if(!buildings[1].isHealSuppressed())throw new AssertionError("unblocked projector");
        var units=new Unit[in.readUnsignedByte()];
        var timer=EnergyFieldAbility.class.getDeclaredField("timer");
        timer.setAccessible(true);
        for(int i=0;i<units.length;i++){
            var u=Vars.content.unit(in.readShort()).create(Team.get(in.readUnsignedByte()));
            u.id=100+i;u.set(in.readFloat(),in.readFloat());u.add();
            units[i]=u;
        }
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        for(int tick=1;tick<=2160;tick++){
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            Vars.state.rules.unitDamageMultiplier=in.readFloat();
            Vars.state.rules.unitHealthMultiplier=in.readFloat();
            boolean reset=in.readBoolean();
            Vars.state.rules.coreCapture=in.readBoolean();
            if(reset){
                for(var u:units){
                    u.health=in.readFloat();
                    u.shield=in.readFloat();
                }
                for(var b:buildings)b.health=in.readFloat();
            }
            for(int i:new int[]{0,5})units[i].abilities[0].update(units[i]);
            boolean fired=timer.getFloat(units[0].abilities[0])==0f;
            if(in.readBoolean()!=fired)throw new AssertionError("energy pulse at "+tick);
            if(fired)pulses++;
            for(int i=0;i<units.length;i++){
                var u=units[i];
                String key="energy n="+units.length+" tick="+tick+" id="+u.id+" "+u.type;
                CheckTerrain.equal(key+" health",in.readFloat(),u.health);
                CheckTerrain.equal(key+" shield",in.readFloat(),u.shield);
                CheckTerrain.equal(key+" status",in.readFloat(),u.getDuration(StatusEffects.electrified));
                if(i==0 || i==5)CheckTerrain.equal(key+" timer",in.readFloat(),timer.getFloat(u.abilities[0]));
                targets++;
            }
            for(var b:buildings){
                CheckTerrain.equal("energy n="+units.length+" tick="+tick+" "+b.block+" pos="+b.pos(),in.readFloat(),b.health);
                builds++;
            }
        }
        for(var u:units)u.remove();
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"area-fields.bin"))))){
            suppression(in);
            energy(in);
            energy(in);
            if(in.read()!=-1)throw new AssertionError("trailing area field data");
        }
        CheckFieldTurns.run(args[0]);
        CheckPilotFields.run(args[0]);
        CheckPilotGuns.run(args[0]);
        System.out.println("OK area fields build="+Version.buildString()+" suppressed="+suppressed+" pulses="+pulses+" targets="+targets+" buildings="+builds);
    }
}
