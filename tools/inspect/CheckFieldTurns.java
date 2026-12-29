import arc.Events;
import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.GameState;
import mindustry.entities.abilities.*;
import mindustry.game.EventType;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Compare complete unit turns, including which targets already moved and
 * which have yet to tick down a newly applied status. */
final class CheckFieldTurns {
    private static int errors,hits,heals,boosts,blocked;

    private static void ocean(){
        Groups.clear();
        Vars.state=new GameState();
        Vars.state.rules.pvp=true;
        Vars.state.rules.waves=false;
        Vars.state.rules.unitCap=100;
        Vars.world.resize(40,40).fill();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++){
            Vars.world.tiles.set(x,y,new Tile(x,y,x<12 || y>20 ? 21 : 33,0,0));
        }
        Events.fire(new EventType.WorldLoadEvent());
        Groups.resize(-48,-48,416,416);
        Time.clear();
        Time.setInternalTime(240);
        Time.time=240;
        Time.delta=1;
        Mathf.rand.setSeed(1111);
    }

    private static Unit unit(int id,int kind,int team,float x,float y,float vx)throws Exception{
        Unit u=Vars.content.unit(kind).create(Team.get(team));
        u.id=id;
        u.set(x,y);
        u.vel.x=vx;
        u.rotation=0;
        u.add();
        u.updateLastPosition();
        if(kind==0){
            u.health=100;
            u.shield=9;
        }
        for(var ability:u.abilities){
            Class<?> type;
            float period;
            if(ability instanceof SuppressionFieldAbility f && f.active){
                type=SuppressionFieldAbility.class;
                period=f.maxDelay;
            }else if(ability instanceof EnergyFieldAbility f){
                type=EnergyFieldAbility.class;
                period=f.reload;
            }else if(ability instanceof StatusFieldAbility f){
                type=StatusFieldAbility.class;
                period=f.reload;
            }else continue;
            var timer=type.getDeclaredField("timer");
            timer.setAccessible(true);
            timer.setFloat(ability,period-1);
        }
        return u;
    }

    private static void step(){
        Time.update();
        Vars.state.teams.updateTeamStats();
        Groups.bullet.updatePhysics();
        Groups.unit.updatePhysics();
        Groups.unit.update();
    }

    private static void check(DataInputStream in,String key,float... observed)throws Exception{
        String error="";
        for(int j=0;j<observed.length;j++){
            float rust=in.readFloat(),value=observed[j];
            if(!(Math.abs(rust-value)<0.001f))error+=" #"+j+" Rust="+rust+" JAR="+value;
        }
        if(!error.isEmpty()){
            errors++;
            System.err.println(key+error);
        }
    }

    private static void duels(DataInputStream in)throws Exception{
        int losses=0;
        for(int n=0;n<12;n++){
            ocean();
            boolean first=in.readBoolean();
            float shield=in.readFloat(),hp=in.readFloat();
            int[] ids={in.readInt(),in.readInt()};
            var pair=new Unit[2];
            for(int i=0;i<2;i++){
                int k=first?i:1-i;
                pair[k]=unit(ids[k],33,k+1,64,k==0?74:242,0);
                pair[k].health=hp;
                pair[k].shield=shield;
            }
            step();
            for(var u:pair){
                int id=u.id;
                boolean live=in.readBoolean();
                String key="duel="+n+" id="+id+" hp="+hp+" shield="+shield;
                if(!u.isAdded())losses++;
                if(live!=u.isAdded()){
                    errors++;
                    System.err.println(key+" alive Rust="+live+" JAR="+u.isAdded());
                }
                if(live)check(in,key,u.health,u.shield,u.getDuration(mindustry.content.StatusEffects.electrified));
            }
        }
        if(losses!=4)throw new AssertionError("field duel casualties");
        System.out.println("Field duels cases=12 losses="+losses);
    }

    static void run(String dir)throws Exception{
        Vars.indexer=new BlockIndexer();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(dir,"field-turns.bin"))))){
            for(int i=0;i<108;i++){
                ocean();
                int kind=in.readShort(),team=in.readUnsignedByte();
                boolean first=in.readBoolean();
                float x=in.readFloat(),vx=in.readFloat(),tx=in.readFloat();
                int ownerId=in.readInt(), targetId=in.readInt();
                Unit owner=first ? unit(ownerId,kind,1,64,128,vx) : null;
                Unit target=unit(targetId,0,team,x,128,tx);
                if(!first)owner=unit(ownerId,kind,1,64,128,vx);
                step();
                float charged=target.getDuration(mindustry.content.StatusEffects.electrified);
                float boost=target.getDuration(mindustry.content.StatusEffects.overclock);
                if(charged>0)hits++;
                if(target.health>100)heals++;
                if(boost>0)boosts++;
                check(in,"field="+kind+" team="+team+" first="+first+" x="+x+" vx="+vx+" tx="+tx,
                    owner.x,target.x,target.health,target.shield,charged,boost);
            }
            for(int i=0;i<27;i++){
                ocean();
                if(in.readUnsignedByte()!=1)throw new AssertionError("suppression target count");
                var tile=Vars.world.tile(in.readInt());
                tile.setBlock(Vars.content.block(in.readShort()),Team.get(in.readUnsignedByte()),0);
                Vars.indexer.addIndex(tile);
                int kind=in.readShort();
                float x=in.readFloat(),y=in.readFloat(),vx=in.readFloat();
                var owner=unit(in.readInt(),kind,1,x,y,vx);
                step();
                float remaining=tile.build.healSuppressionTime-Time.time;
                if(remaining>=0)blocked++;
                check(in,"field="+kind+" x="+x+" vx="+vx,owner.x,remaining<0 ? -1 : remaining);
            }
            duels(in);
            if(in.read()!=-1)throw new AssertionError("trailing field turns");
        }
        System.out.println("Field turns cases=135 hits="+hits+" heals="+heals+" boosts="+boosts+" suppressed="+blocked);
        if(hits!=18 || heals!=18 || boosts!=18 || blocked!=13)throw new AssertionError("field coverage");
        if(errors!=0)throw new AssertionError(errors+" differing field turns");
    }
}
