import arc.Events;
import arc.util.Time;
import java.io.*;
import java.lang.reflect.Field;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.StatusEffects;
import mindustry.core.Version;
import mindustry.entities.Puddles;
import mindustry.entities.abilities.*;
import mindustry.game.EventType;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Evaluate initialized fields, including their private reload and smart heal clocks. */
public final class CheckFields {
    static int ticks,bodies,pools;
    static Field clock(Class<?> type,String key)throws Exception{
        var f=type.getDeclaredField(key);
        f.setAccessible(true);
        return f;
    }

    static Field[] timers(Ability field)throws Exception{
        String[] keys=field==null?new String[0]:field instanceof RepairFieldAbility?
            new String[]{"healTimer","downTimer","healthMissing","healthChange"}:new String[]{"timer"};
        Field[] timers=new Field[keys.length];
        for(int i=0;i<keys.length;i++)timers[i]=CheckFields.clock(
            field instanceof RepairFieldAbility?RepairFieldAbility.class:
            field instanceof ShieldRegenFieldAbility?ShieldRegenFieldAbility.class:StatusFieldAbility.class,keys[i]);
        return timers;
    }

    static void group(DataInputStream in)throws Exception{
        int type=in.readShort(),index=in.readUnsignedByte();
        var units=new Unit[in.readUnsignedByte()];
        for(int i=0;i<units.length;i++){
            var u=Vars.content.unit(in.readShort()).create(Team.get(in.readUnsignedByte()));
            u.set(in.readFloat(),in.readFloat());
            u.id=500+i;
            u.add();
            units[i]=u;
        }
        var owner=units[0];
        var site=Vars.world.tile(22,20);
        site.setBlock(Vars.content.block(216),Team.sharded,0);
        site.build.health=100f;
        var ability=owner.abilities[index];
        String[] names=ability instanceof RepairFieldAbility?
            new String[]{"healTimer","downTimer","healthMissing","healthChange"}:new String[]{"timer"};
        var clocks=new Field[names.length];
        for(int i=0;i<clocks.length;i++)clocks[i]=clock(ability instanceof RepairFieldAbility?
            RepairFieldAbility.class:ability instanceof ShieldRegenFieldAbility?
            ShieldRegenFieldAbility.class:StatusFieldAbility.class,names[i]);
        Vars.state.teams.updateTeamStats();
        for(int tick=1;tick<=1440;tick++){
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            for(var u:units){
                float damage=in.readFloat();
                if(damage>0)u.health=Math.max(1f,u.health-damage);
                if(tick%131==1)u.shield=in.readFloat();
            }
            for(var field:owner.abilities)field.update(owner);
            CheckTerrain.equal("unaffected wall",100f,site.build.health);
            String label=owner.type.name+" n="+units.length+" tick="+tick;
            for(var t:units){
                String key=label+" id="+t.id;
                CheckTerrain.equal(key+" health",in.readFloat(),t.health);
                CheckTerrain.equal(key+" shield",in.readFloat(),t.shield);
                CheckTerrain.equal(key+" overclock",in.readFloat(),t.getDuration(StatusEffects.overclock));
                bodies++;
            }
            for(var f:clocks)CheckTerrain.equal(label+" "+f.getName(),in.readFloat(),f.getFloat(ability));
            ticks++;
        }
        for(var u:units)u.remove();
    }

    static void regeneration(DataInputStream in)throws Exception{
        var unit=Vars.content.unit(in.readShort()).create(Team.sharded);
        var tiles=new Tile[in.readUnsignedByte()];
        for(int i=0;i<tiles.length;i++){
            tiles[i]=Vars.world.tile(in.readInt());
            Puddles.deposit(tiles[i],Vars.content.liquid(in.readShort()),19.25f);
        }
        for(int tick=0;tick<960;tick++){
            Time.delta=in.readFloat();
            boolean reset=in.readBoolean();
            if(reset)for(var tile:tiles)Puddles.get(tile).amount=19.25f;
            unit.set(in.readFloat(),128f);
            unit.elevation=in.readFloat();
            float initial=in.readFloat();
            if(reset)unit.health=initial;
            CheckTerrain.equal("starting health",initial,unit.health);
            for(var a:unit.abilities)a.update(unit);
            CheckTerrain.equal(unit.type+" regen tick="+tick,in.readFloat(),unit.health);
            for(var t:tiles){
                CheckTerrain.equal("pool "+t+" tick="+tick,in.readFloat(),Puddles.get(t).amount);
                pools++;
            }
            ticks++;
        }
        for(var t:tiles)Puddles.get(t).remove();
    }

    static void order(String dir)throws Exception{
        var target=Vars.content.unit(0);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(dir,"field-order.bin"))))){
            for(int k=0;k<128;k++){
                Vars.world.resize(in.readInt(),in.readInt());
                var bounds=Vars.world.getQuadBounds(new arc.math.geom.Rect());
                var index=new arc.math.geom.QuadTree<Unit>(bounds);
                for(int i=0;i<128;i++){
                    var t=target.create(Team.sharded);
                    t.id=i;
                    t.set(in.readFloat(),in.readFloat());
                    t.hitSize=in.readFloat();
                    index.insert(t);
                }
                var out=new arc.struct.Seq<Unit>();
                index.intersect(bounds,out);
                if(in.readInt()!=out.size)throw new AssertionError("tree size "+k);
                for(var t:out)if(t.id!=in.readInt())throw new AssertionError("unit order "+k+" id="+t.id);
            }
            if(in.read()!=-1)throw new AssertionError("trailing tree data");
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        Vars.world.resize(40,40).fill();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Events.fire(new EventType.WorldLoadEvent());
        Groups.resize(-48,-48,416,416);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"unit-fields.bin"))))){
            for(int i=0;i<14;i++)group(in);
            for(int i=0;i<2;i++)regeneration(in);
            if(in.read()!=-1)throw new AssertionError("trailing unit field data");
        }
        order(args[0]);
        System.out.println("OK unit fields build="+Version.buildString()+" ticks="+ticks+" targets="+bodies+" puddles="+pools+" layouts=128");
    }
}
