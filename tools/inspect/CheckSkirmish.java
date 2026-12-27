import arc.Core;
import arc.math.*;
import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;

/** Run autonomous guns after the moving units. Inputs specify the velocity
 * for this tick, with no target or firing hints passed to the guns. */
public final class CheckSkirmish {
    static DataInputStream in;
    static int trial,tick,failed,shots,projectiles,snapshots,states,stacked,multiple;
    static final Map<Class<?>,java.lang.reflect.Field> fields=new HashMap<>();

    // Opposite effects can replace a slot with a type that is already
    // present later in the list. getDuration returns only its first match.
    static void entries(Unit u)throws Exception {
        var field=fields.get(u.getClass());
        if(field==null){
            field=u.getClass().getDeclaredField("statuses");
            field.setAccessible(true);
            fields.put(u.getClass(),field);
        }
        var values=(arc.struct.Seq<?>)field.get(u);
        int count=in.readUnsignedByte();
        if(values.size!=count)throw new AssertionError("case="+trial+" tick="+tick+
            " unit="+u.id+" entries Rust="+count+" JAR="+values.size);
        if(count>1)multiple++;
        for(var v:values){
            var e=(mindustry.entities.units.StatusEntry)v;
            same("entry",in.readShort(),e.effect.id);
            check("remaining",e.time);
            check("interval",e.damageTime);
        }
    }
    static final Set<String> errors=new LinkedHashSet<>();

    static void fail(String key,String diff){
        failed++;
        if(errors.add(trial+"/"+key) && errors.size()<90)
            System.err.println("case="+trial+" tick="+tick+" "+key+" "+diff);
    }
    static void same(String key,float rust,float actual){
        if(Float.floatToIntBits(rust)!=Float.floatToIntBits(actual))
            fail(key,"Rust="+rust+" JAR="+actual);
    }
    static void check(String key,float actual)throws IOException{
        same(key,in.readFloat(),actual);
    }

    static void run() throws Exception{
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=false;
        for(int x=0;x<40;x++)for(int y=0;y<40;y++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var guns=new TurretBuild[3];
        int[] items=new int[3], liquids=new int[3];
        for(int i=0;i<guns.length;i++){
            var tile=Vars.world.tile(in.readInt());
            tile.setBlock(Vars.content.block(in.readShort()),Team.sharded,0);
            guns[i]=(TurretBuild)tile.build;
            guns[i].placed();
            guns[i].health=320;
            items[i]=in.readShort();
            liquids[i]=in.readShort();
        }
        var units=new Unit[12];
        for(int i=0;i<units.length;i++){
            var u=Vars.content.unit(in.readShort()).create(Team.crux);
            u.controller(new AIController(){@Override public void updateUnit(){}});
            u.id=600+i;
            u.set(in.readFloat(),in.readFloat());
            u.add();
            u.updateLastPosition();
            u.shield=12;
            u.health=100000;
            units[i]=u;
        }
        Time.clear();
        Time.time=240;
        Time.setInternalTime(240);
        Mathf.rand.setSeed(1123);
        for(tick=0;tick<720;tick++){
            Time.update();
            Vars.state.teams.updateTeamStats();
            Groups.bullet.updatePhysics();
            Groups.unit.updatePhysics();
            for(var u:units){
                u.vel.set(in.readFloat(),in.readFloat());
                int status=in.readUnsignedByte();
                if(status!=0)u.apply(Vars.content.statusEffects().get(status),87f);
            }
            Groups.unit.update();
            for(int i=0;i<guns.length;i++){
                var t=guns[i];
                if(t.power!=null)t.power.status=1;
                if(items[i]>=0){
                    var item=Vars.content.item(items[i]);
                    while(t.acceptItem(t,item))t.handleItem(t,item);
                }
                if(liquids[i]>=0){
                    var l=Vars.content.liquid(liquids[i]);
                    float amount=t.block.liquidCapacity-t.liquids.get(l);
                    if(amount>0)t.liquids.add(l,amount);
                }
            }
            Groups.build.update();
            Groups.bullet.update();
            Groups.bullet.collide();
            for(int i=0;i<guns.length;i++){
                var t=guns[i];
                String k="gun"+i+" ";
                same(k+"target",in.readInt(),t.target instanceof Unit u?u.id:-1);
                check(k+"aimX",t.targetPos.x);
                check(k+"aimY",t.targetPos.y);
                check(k+"rotation",t.rotation);
                check(k+"reload",t.reloadCounter);
                check(k+"warmup",t.shootWarmup);
                check(k+"liquid",t.liquids==null?0:t.liquids.currentAmount());
                same(k+"shots",in.readInt(),t.totalShots);
                if(tick%90==0 || tick==719){
                    var raw=new ByteArrayOutputStream();
                    t.writeSync(Writes.get(new DataOutputStream(raw)));
                    int diff=Arrays.mismatch(in.readNBytes(in.readInt()),raw.toByteArray());
                    if(diff!=-1)fail(k+"sync","offset="+diff);
                    snapshots++;
                }
            }
            for(var u:units){
                check("x",u.x);
                check("y",u.y);
                check("health",u.health);
                check("shield",u.shield);
                check("health multiplier",u.healthMultiplier);
                check("speed multiplier",u.speedMultiplier);
                check("reload multiplier",u.reloadMultiplier);
                entries(u);
                int active=0;
                for(var effect:Vars.content.statusEffects()){
                    float time=u.getDuration(effect);
                    check("status"+effect.id,time);
                    if(time>0)active++;
                }
                if(active>1)stacked++;
                states++;
            }
            int count=in.readInt();
            same("bullets",count,Groups.bullet.size());
            for(int i=0;i<count;i++){
                int type=in.readShort();
                float x=in.readFloat(),y=in.readFloat(),time=in.readFloat(),vx=in.readFloat(),vy=in.readFloat();
                if(i>=Groups.bullet.size())continue;
                var b=Groups.bullet.index(i);
                same("bullet",type,b.type.id);
                same("bullet x",x,b.x);
                same("bullet y",y,b.y);
                same("time",time,b.time);
                same("vx",vx,b.vel.x);
                same("vy",vy,b.vel.y);
                projectiles++;
            }
            if(in.readLong()!=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong())
                fail("random","state differs");
        }
        for(var t:guns)shots+=t.totalShots;
    }
    public static void main(String[] args) throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Vars.world.resize(40,40).fill();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-48,-48,416,416);
        var path=Path.of(args[0],"skirmish-"+Version.buildString()+".bin");
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            in=stream;
            for(trial=0;trial<6;trial++)run();
            if(in.read()!=-1)throw new AssertionError("trailing data");
        }
        if(failed!=0)throw new AssertionError("skirmish differences "+failed);
        System.out.println("OK skirmish build="+Version.buildString()+" shots="+shots+
            " states="+states+" stacked="+stacked+" multiple="+multiple+" projectiles="+projectiles+" snapshots="+snapshots);
    }
}
