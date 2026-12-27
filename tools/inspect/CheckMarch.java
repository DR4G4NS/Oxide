import arc.Core;
import arc.math.Mathf;
import arc.math.geom.Vec2;
import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.Blocks;
import mindustry.content.Items;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;

/** Give three groups one move order and let the original controllers,
 * support abilities and three live guns interact for twelve seconds. */
public final class CheckMarch {
    static int layout,tick,bodies,healed,shielded,hurt,moving,shots,records;
    static int destroyed,switches,clocks,overclock;
    static int mounts,triggered,launched,damaged,projectiles;
    static final Set<String> failures=new LinkedHashSet<>();
    static void same(String key,float rust,float jar){
        if(Float.floatToIntBits(rust)==Float.floatToIntBits(jar))return;
        if(failures.add(layout+" "+key) && failures.size()<=80)
            System.err.println("layout="+layout+" tick="+tick+" "+key+" Rust="+rust+" JAR="+jar);
    }
    static void run(DataInputStream in)throws Exception{
        boolean variable=layout>=20;
        boolean battery=layout>=16 && layout<20;
        boolean attack=layout>=4, siege=(layout>=8 && layout<12) || battery;
        boolean escort=variable || (layout>=12 && layout<16);
        boolean[] fallen=new boolean[3];
        int[] previous=new int[escort?22:12];
        Arrays.fill(previous,-1);
        Groups.clear();
        Groups.updatePooling();
        // A new world has its own clock. A pooled bullet retains its
        // Interval across resets, so layouts must start with a fresh
        // pool as well. Keep regular pooling within each layout.
        arc.util.pooling.Pools.set(Bullet.class,null);
        if(escort){
            // Random weave is seeded by bullet ID. Both worlds number
            // projectiles in insertion order, independently of pooled
            // visual effects and unrelated entities created in this JVM.
            Groups.bullet=new mindustry.entities.EntityGroup<Bullet>(Bullet.class,true,false,
                (value,index)->((Bullet)value).setIndex__bullet(index)){
                int next=4_000_000;
                @Override public int addIndex(Bullet b){
                    b.id=next++;
                    return super.addIndex(b);
                }
            };
            Groups.bullet.resize(-250,-250,1400,1400);
        }
        Vars.world.setGenerating(true);
        Time.clear();
        // Each layout is a new Rust world. Reset the static branch
        // counter too, so the first lightning arc uses the same seed.
        var seed=mindustry.entities.Lightning.class.getDeclaredField("lastSeed");
        seed.setAccessible(true);
        seed.setInt(null,0);
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=false;
        Vars.indexer=new BlockIndexer();
        Vars.controlPath=new ControlPathfinder();
        for(int y=0;y<112;y++)for(int x=0;x<112;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,escort?26:33,0,0));
        var guns=new TurretBuild[3];
        var ammo=new mindustry.type.Item[guns.length];
        for(int i=0;i<guns.length;i++){
            var type=battery?Vars.content.block(in.readShort()):Blocks.duo;
            ammo[i]=battery?Vars.content.item(in.readShort()):Items.copper;
            var cell=Vars.world.tile(in.readInt());
            cell.setBlock(type,Team.crux,0);
            guns[i]=(TurretBuild)cell.build;
            guns[i].placed();
            type.placeEnded(cell,null,0,null);
            if(!siege)guns[i].health=attack?50000:320;
            Vars.indexer.addIndex(cell);
        }
        var units=new Unit[previous.length];
        var fields=new mindustry.entities.abilities.Ability[units.length];
        var timers=new java.lang.reflect.Field[units.length][];
        for(int i=0;i<units.length;i++){
            int id=in.readInt();
            var unit=Vars.content.unit(in.readShort()).create(Team.sharded);
            unit.id=id;
            unit.set(in.readFloat(),in.readFloat());
            unit.rotation=137;
            unit.add();
            unit.updateLastPosition();
            unit.health=in.readFloat();
            unit.shield=15;
            if(escort){
                int slot=in.readShort();
                fields[i]=slot<0?null:unit.abilities[slot];
                timers[i]=CheckFields.timers(fields[i]);
            }
            var ai=unit.command();
            ai.command(UnitCommand.moveCommand);
            if(!attack)ai.setStance(UnitStance.holdFire);
            ai.commandPosition(new Vec2(785,unit.y));
            units[i]=unit;
        }
        CheckPathfinder.pack();
        Vars.world.setGenerating(false);
        Time.time=1000;
        Time.setInternalTime(1000);
        Mathf.rand.setSeed(1123);
        int lost=0;
        boolean dirty=false;
        for(tick=1;tick<=720;tick++){
            arc.Events.fire(mindustry.game.EventType.Trigger.update);
            Vars.state.updateId++;
            Time.delta=variable?in.readFloat():1;
            Vars.state.teams.updateTeamStats();
            Time.update();
            Groups.updatePooling();
            Groups.bullet.updatePhysics();
            Groups.unit.updatePhysics();
            float[][] prev=new float[units.length][];
            for(int i=0;i<units.length;i++){
                var u=units[i];
                prev[i]=new float[]{u.health,u.shield,u.x};
            }
            Groups.unit.update();
            CheckPathfinder.work();
            if(battery){
                int deaths=0;
                for(var gun:guns)if(gun.dead)deaths++;
                if(deaths!=lost){
                    lost=deaths;
                    dirty=true;
                }
                // Use the same worker cadence for every layout, independent
                // of how fast the host runs these simulated ticks.
                if(dirty && tick>=120 && tick%60==0){
                    CheckPathfinder.refresh();
                    dirty=false;
                }
            }
            for(int g=0;g<guns.length;g++){
                var gun=guns[g];
                if(!gun.dead)while(gun.acceptItem(gun,ammo[g]))gun.handleItem(gun,ammo[g]);
            }
            Groups.build.update();
            Groups.bullet.update();
            Groups.bullet.collide();
            for(int i=0;i<units.length;i++){
                Unit u=units[i];
                if(battery){
                    boolean live=in.readBoolean();
                    same("unit"+i+" alive",live?1:0,u.isAdded()?1:0);
                    if(!live)continue;
                }
                String k=i+" "+u.type.name+" ";
                same(k+"x",in.readFloat(),u.x);
                same(k+"y",in.readFloat(),u.y);
                same(k+"vx",in.readFloat(),u.vel.x);
                same(k+"vy",in.readFloat(),u.vel.y);
                same(k+"rotation",in.readFloat(),u.rotation);
                same(k+"health",in.readFloat(),u.health);
                same(k+"shield",in.readFloat(),u.shield);
                if(escort){
                    float duration=u.getDuration(mindustry.content.StatusEffects.overclock);
                    same(k+"overclock",in.readFloat(),duration);
                    if(duration>0)overclock++;
                    if(fields[i]!=null)clocks++;
                    same(k+"speed",in.readFloat(),u.speedMultiplier);
                    same(k+"reload",in.readFloat(),u.reloadMultiplier);
                    same(k+"damage",in.readFloat(),u.damageMultiplier);
                    for(var f:timers[i])same(k+f.getName(),in.readFloat(),f.getFloat(fields[i]));
                }
                bodies++;
                if(u.health>prev[i][0])healed++;
                if(u.shield>prev[i][1])shielded++;
                if(u.health<prev[i][0]||u.shield<prev[i][1])hurt++;
                if(u.x!=prev[i][2])moving++;
                if(attack){
                    if(in.readUnsignedByte()!=u.mounts.length)throw new AssertionError("mount count "+u.type);
                    for(int j=0;j<u.mounts.length;j++){
                        var m=u.mounts[j];
                        String tag=k+"m"+j+" ";
                        same(tag+"shoot",in.readUnsignedByte(),m.shoot?1:0);
                        same(tag+"rotate",in.readUnsignedByte(),m.rotate?1:0);
                        same(tag+"side",in.readUnsignedByte(),m.side?1:0);
                        same(tag+"shots",in.readInt(),m.totalShots);
                        same(tag+"reload",in.readFloat(),m.reload);
                        same(tag+"rotation",in.readFloat(),m.rotation);
                        same(tag+"targetRotation",in.readFloat(),m.targetRotation);
                        same(tag+"warmup",in.readFloat(),m.warmup);
                        same(tag+"aimx",in.readFloat(),m.aimX);
                        same(tag+"aimy",in.readFloat(),m.aimY);
                        if(siege)same(tag+"lock",in.readInt(),m.target instanceof Building b?b.pos():-1);
                        if(siege && m.shoot){
                            for(int g=0;g<guns.length;g++){
                                if(m.target==guns[g]){
                                    if(previous[i]>=0 && previous[i]!=g && fallen[previous[i]])switches++;
                                    previous[i]=g;
                                }
                            }
                        }
                        mounts++;
                        if(m.shoot)triggered++;
                        if(tick==720)launched+=m.totalShots;
                    }
                }
            }
            for(int i=0;i<guns.length;i++){
                var t=guns[i];
                String k="gun"+i+" ";
                if(siege){
                    boolean live=in.readBoolean();
                    same(k+"live",live?1:0,t.dead?0:1);
                    if(!live){
                        if(!fallen[i]){
                            same(k+"shots before destruction",in.readInt(),t.totalShots);
                            shots+=t.totalShots;
                            destroyed++;
                            fallen[i]=true;
                        }
                        continue;
                    }
                }
                same(k+"target",in.readInt(),t.target instanceof Unit u?u.id:-1);
                same(k+"ax",in.readFloat(),t.targetPos.x);
                same(k+"ay",in.readFloat(),t.targetPos.y);
                same(k+"rotation",in.readFloat(),t.rotation);
                same(k+"reload",in.readFloat(),t.reloadCounter);
                same(k+"shots",in.readInt(),t.totalShots);
                if(tick==720)shots+=t.totalShots;
                if(attack){
                    same(k+"health",in.readFloat(),t.health);
                    if(t.health<(siege?t.maxHealth:50000))damaged++;
                }
                if(tick%90==0){
                    var raw=new ByteArrayOutputStream();
                    t.writeSync(Writes.get(new DataOutputStream(raw)));
                    same(k+"body",-1,Arrays.mismatch(in.readNBytes(in.readInt()),raw.toByteArray()));
                    records++;
                }
            }
            if(attack){
                int count=in.readInt();
                same("bullets",count,Groups.bullet.size());
                projectiles+=Groups.bullet.size();
                for(int i=0;i<count;i++){
                    int type=in.readShort();
                    float x=in.readFloat(),y=in.readFloat(),age=in.readFloat(),vx=in.readFloat(),vy=in.readFloat();
                    if(i>=Groups.bullet.size())continue;
                    var b=Groups.bullet.index(i);
                    same("bullet",type,b.type.id);
                    same("bullet x",x,b.x);
                    same("bullet y",y,b.y);
                    same("age",age,b.time);
                    same("vx",vx,b.vel.x);
                    same("vy",vy,b.vel.y);
                }
                long state=in.readLong();
                long actual=new arc.math.Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong();
                if(state!=actual && failures.add(layout+" random"))
                    System.err.println("layout="+layout+" tick="+tick+" random Rust="+state+" JAR="+actual);
            }
        }
    }

    static void checkFootprint()throws Exception{
        var origin=Vars.world.tile(24,24);
        for(var block:new mindustry.world.Block[]{Blocks.copperWall,Blocks.copperWallLarge,
                Blocks.thoriumReactor,Blocks.spectre,Blocks.smite}){
            origin.setBlock(block,Team.crux,0);
            CheckPathfinder.pack();
            origin.remove();
            int start=24-(block.size-1)/2, end=start+block.size-1;
            for(int x=start-1;x<=end+1;x++){
                for(int y=start-1;y<=end+1;y++){
                    boolean corner=(x<start || x>end) && (y<start || y>end);
                    boolean expected=!corner && !(x==24 && y==24) && !(x==end && y==end);
                    if(PathTile.nearSolid(Vars.pathfinder.get(x,y))!=expected)
                        throw new AssertionError("proximity after removing "+block+" at "+x+","+y);
                }
            }
        }
    }

    static void checkProximity()throws Exception{
        var origin=Vars.world.tile(10,10);
        var east=Vars.world.tile(11,10);
        proximity(false,false);
        origin.setBlock(Blocks.copperWall,Team.crux,0);
        proximity(true,true);
        origin.remove();
        proximity(true,true);
        east.setBlock(Blocks.conveyor,Team.sharded,0);
        proximity(true,false);
        CheckPathfinder.pack();
        proximity(false,false);
    }
    static void proximity(boolean neighbors,boolean east){
        for(int[] p:new int[][]{{9,10},{11,10},{10,9},{10,11},{9,9}}){
            int x=p[0],y=p[1];
            boolean expected=x==11?east:(x==10 || y==10)&&neighbors;
            if(PathTile.nearSolid(Vars.pathfinder.get(x,y))!=expected)
                throw new AssertionError("neighbor after changing wall "+x+","+y+" expected="+expected);
        }
    }
    public static void main(String[] args)throws Exception{
        verify(args,false);
    }
    static void verify(String[] args,boolean escort)throws Exception{
        verify(args,escort?"convoy":"march");
    }
    static void verify(String[] args,String label)throws Exception{
        boolean variable=label.equals("escort");
        boolean escort=variable || label.equals("convoy");
        boolean battery=label.equals("battery");
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckPathfinder.init(112,112);
        Vars.collisions=new EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-250,-250,1400,1400);
        var file=Path.of(args[0],label+"-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
            int first=variable?20:battery?16:escort?12:0;
            int end=first==0?12:first+4;
            for(layout=first;layout<end;layout++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing groups");
        }
        if(!escort&&!battery)checkProximity();
        if(battery)checkFootprint();
        if(!failures.isEmpty())throw new AssertionError(failures.size()+" divergent properties");
        System.out.println("OK "+label+" build="+Version.buildString()+" bodies="+bodies+" healed="+healed
            +" shielded="+shielded+" hurt="+hurt+" moving="+moving+" shots="+shots+" snapshots="+records
            +" mounts="+mounts+" triggered="+triggered+" launched="+launched+" damaged="+damaged+" projectiles="+projectiles+" destroyed="+destroyed+" switches="+switches
            +(escort?" clocks="+clocks+" overclock="+overclock:""));
    }
}
