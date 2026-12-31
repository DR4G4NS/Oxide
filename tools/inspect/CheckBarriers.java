import arc.Events;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.entities.abilities.*;
import mindustry.game.EventType;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Cross-check two team rules and both unit shield implementations on real bodies. */
public final class CheckBarriers {
    static DataInputStream in;
    static int absorbed,reflected,pushed,safe;
    static String key;

    static void check(String label,float value)throws Exception{
        CheckTerrain.equal(key+" "+label,in.readFloat(),value);
    }

    @SuppressWarnings("unchecked")
    static void rounds()throws Exception{
        int kind=in.readShort();
        Vars.state.rules.unitHealthMultiplier=in.readFloat();
        var owner=Vars.content.unit(kind).create(Team.sharded);
        owner.set(160,160);
        int slot=kind==66?1:0;
        var shield=owner.abilities[slot];
        boolean arc=shield instanceof ShieldArcAbility;
        var scale=(arc?ShieldArcAbility.class:ForceFieldAbility.class).getDeclaredField(arc?"widthScale":"radiusScale");
        var broken=ForceFieldAbility.class.getDeclaredField("wasBroken");
        scale.setAccessible(true);
        broken.setAccessible(true);
        for(int tick=0;tick<960;tick++){
            key="unit="+kind+" tick="+tick;
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            owner.rotation=in.readFloat();
            if(in.readBoolean()){
                if(arc)shield.data=in.readFloat();
                else owner.shield=in.readFloat();
            }
            var bullets=new Bullet[8];
            Groups.bullet.clear();
            Groups.bullet.tree().clear();
            for(int i=0;i<bullets.length;i++){
                var b=bullets[i]=Bullet.create();
                b.type=Vars.content.bullet(in.readShort());
                b.team=Team.get(in.readUnsignedByte());
                b.damage=in.readFloat();
                b.hitSize=b.type.hitSize;
                b.buildingDamageMultiplier=b.type.buildingDamageMultiplier;
                b.set(in.readFloat(),in.readFloat());
                b.vel.set(in.readFloat(),in.readFloat());
                b.deltaX=in.readFloat();
                b.deltaY=in.readFloat();
                b.lifetime=85f;
                b.time=12f;
                Groups.bullet.add(b);
            }
            Groups.bullet.tree().fill(Groups.bullet.rawSeq());
            boolean active=arc && shield.data+((ShieldArcAbility)shield).regen*Time.delta>0f;
            shield.update(owner);
            check("shield",owner.shield);
            check("data",shield.data);
            check("scale",scale.getFloat(shield));
            if(!arc)active=!broken.getBoolean(shield);
            if(in.readBoolean()!=active)throw new AssertionError(key+" broken state");
            for(int i=0;i<bullets.length;i++){
                var b=bullets[i];
                int fate=in.readUnsignedByte();
                if(fate!=(b.absorbed?0:b.team.id))throw new AssertionError(key+" projectile="+i+" team="+fate+" jar="+b.team+" absorbed="+b.absorbed);
                if(b.absorbed){absorbed++;continue;}
                if((b.owner==owner)!=in.readBoolean())throw new AssertionError(key+" shooter");
                if(b.owner==owner)reflected++;
                check("x",b.x);check("y",b.y);
                check("vx",b.vel.x);check("vy",b.vel.y);
                check("age",b.time);check("block multiplier",b.buildingDamageMultiplier);
            }
        }
        Groups.bullet.clear();
        Groups.bullet.tree().clear();
    }

    static void bodies()throws Exception{
        Vars.state.rules.unitHealthMultiplier=1f;
        Vars.state.rules.unitDamageMultiplier=1.5f;
        Time.delta=1f;
        var owner=Vars.content.unit(47).create(Team.sharded);
        owner.set(160,160);
        var shield=owner.abilities[0];
        for(int tick=0;tick<960;tick++){
            Time.time++;
            Groups.updatePooling();
            var u=Vars.content.unit(in.readShort()).create(Team.get(in.readUnsignedByte()));
            key="body="+u.type+" tick="+tick;
            owner.rotation=in.readFloat();
            shield.data=in.readFloat();
            float x=in.readFloat(),y=in.readFloat();
            u.set(x,y);
            u.vel.set(in.readFloat(),in.readFloat());
            u.health=in.readFloat();
            u.add();
            Vars.state.teams.updateTeamStats();
            u.deltaX=in.readFloat();
            u.deltaY=in.readFloat();
            Time.delta=in.readFloat();
            arc.math.Mathf.rand.setSeed(125);
            shield.update(owner);
            check("arc data",shield.data);
            if(in.readBoolean()!=u.isAdded())throw new AssertionError(key+" removed");
            if(u.isAdded()){
                check("x",u.x);check("y",u.y);
                check("vx",u.vel.x);check("vy",u.vel.y);
                check("push random",arc.math.Mathf.rand.nextFloat());
                if(x!=u.x||y!=u.y)pushed++;
                u.remove();
            }else safe++;
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        Vars.world.resize(40,40).fill();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Events.fire(new EventType.WorldLoadEvent());
        Groups.resize(-250,-250,820,820);
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"barriers-"+Version.buildString()+".bin"))))){
            in=stream;
            for(int group=0;group<8;group++)rounds();
            bodies();
            if(in.read()!=-1)throw new AssertionError("extra barrier data");
        }
        System.out.println("OK barriers build="+Version.buildString()+" shots=61440 bodies=960 absorbed="+absorbed+" reflected="+reflected+" pushed="+pushed+" safe="+safe);
    }
}
