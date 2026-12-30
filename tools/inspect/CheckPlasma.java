import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.gen.*;
import mindustry.game.Team;
import mindustry.content.UnitTypes;

/** Navanax plasma weapons track, fire and keep moving independently of the EMP. */
public final class CheckPlasma {
    static int mode,tick,failed,mount;
    static DataInputStream in;
    static final Set<String> seen=new HashSet<>();
    static void diff(String key,Object rust,Object actual){
        failed++;
        if(seen.add(mode+"/"+key) && seen.size()<=60)
            System.err.println(mode+"/"+mount+" t="+tick+" "+key+" Rust="+rust+" JAR="+actual);
    }
    static void check(String key,float actual) throws IOException{
        float expected=in.readFloat();
        if(!(Math.abs(expected-actual)<=0.0005f))diff(key,expected,actual);
    }
    static void check(String key,boolean actual) throws IOException{
        boolean expected=in.readBoolean();
        if(actual!=expected)diff(key,expected,actual);
    }
    static void opening(){
        Groups.updatePooling();
        arc.util.pooling.Pools.set(Bullet.class,null);
        var u=UnitTypes.navanax.create(Team.sharded);
        u.set(200,200);u.rotation=90;u.id=42;u.add();
        var target=UnitTypes.dagger.create(Team.crux);
        target.set(200,250);target.health=1_000_000f;target.id=43;target.add();
        Time.clear();Time.time=0;Time.setInternalTime(0);
        Time.delta=1f;
        for(int tick=1;tick<=10;tick++){
            Time.update();
            Groups.updatePooling();
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            Groups.bullet.updatePhysics();
            for(int i=2;i<6;i++){
                var m=u.mounts[i];
                m.weapon.update(u,m);
            }
            Groups.bullet.update();
            Groups.bullet.collide();
            float hp=tick<5?1_000_000f:tick<7?999_946f:tick<10?999_892f:999_838f;
            if(target.health!=hp)throw new AssertionError("Initial plasma damage at tick "+tick+": "+target.health);
        }
    }
    public static void main(String[] args) throws Exception{
        Version.init();
        CheckTerrain.init();
        Vars.world.resize(40,40).fill();
        int shots=0, carrierLocks=0, emptyLocks=0, alternate=0, carrierFire=0;
        var path=Path.of(args[0],"bullet-plasma-"+Version.buildString()+".bin");
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            in=stream;
            for(mode=0;mode<7;mode++){
                var cargo = mode < 4 ? null : new mindustry.world.blocks.payloads.BuildPayload(Vars.content.block(216), Team.crux);
                var u=UnitTypes.navanax.create(Team.sharded);
                u.set(160,160);u.rotation=90;u.id=42;u.add();
                Unit[] targets=new Unit[2];
                for(int i=0;i<2;i++){
                    var victim = (mode >= 4 && i == 0 ? Vars.content.unit(58 + mode - 4)
                        : UnitTypes.dagger).create(Team.crux);
                    victim.id=43+i;victim.health=100000;victim.add();
                    targets[i]=victim;
                }
                Time.clear();Time.time=240;Time.setInternalTime(240);
                Mathf.rand.setSeed(1111);
                for(tick=1;tick<=420;tick++){
                    Time.update();
                    Groups.updatePooling();
                    u.set(in.readFloat(),in.readFloat());u.rotation=in.readFloat();
                    boolean loaded = mode >= 4 && in.readBoolean();
                    if (mode >= 4) {
                        var payloads = (mindustry.gen.Payloadc)targets[0];
                        payloads.payloads().clear();
                        if (loaded) payloads.addPayload(cargo);
                    }
                    for(var victim:targets)victim.set(in.readFloat(),in.readFloat());
                    Vars.state.teams.updateTeamStats();
                    Groups.unit.updatePhysics();
                    Groups.bullet.updatePhysics();
                    for(int i=2;i<6;i++){
                        var m=u.mounts[i];
                        m.weapon.update(u,m);
                    }
                    Groups.bullet.update();
                    Groups.bullet.collide();
                    for(mount=2;mount<6;mount++){
                        var m=u.mounts[mount];
                        int expected=in.readInt(),actual=m.target==null ? 0 : m.target.id();
                        if (mode >= 4) {
                            if (actual == 43) {
                                carrierLocks++;
                                if (!loaded) emptyLocks++;
                            }
                            if (actual == 44) alternate++;
                            if (m.shoot) carrierFire++;
                        }
                        if(expected!=actual)diff("lock",expected,actual);
                        check("shoot",m.shoot);check("rotate",m.rotate);
                        check("aimX",m.aimX);check("aimY",m.aimY);
                        check("reload",m.reload);check("retarget",m.retarget);
                        check("rotation",m.rotation);check("warmup",m.warmup);
                        var b=m.bullet;
                        boolean live=b!=null&&b.isAdded(), rust=in.readBoolean();
                        if(live!=rust)diff("live",rust,live);
                        if(live && b.time==1)shots++;
                        if(live && rust){
                            check("x",b.x);check("y",b.y);check("time",b.time);check("angle",b.rotation());
                            check("bx",b.aimX);check("by",b.aimY);check("damage",b.damage);
                        }else if(rust)in.skipNBytes(28);
                    }
                    for(var victim:targets)check("hp"+victim.id,victim.health);
                    int count=in.readInt();
                    var fires=new TreeSet<Integer>();
                    for(var tile:Vars.world.tiles)if(mindustry.entities.Fires.get(tile)!=null)fires.add(tile.pos());
                    var positions=new TreeSet<Integer>();
                    for(int i=0;i<count;i++)positions.add(in.readInt());
                    if(!fires.equals(positions))diff("fires",positions,fires);
                    long next=in.readLong();
                    var rng=new arc.math.Rand(Mathf.rand.seed0,Mathf.rand.seed1);
                    long actualRand=rng.nextLong();
                    if(next!=actualRand)diff("state",next,actualRand);
                }
                long rand=in.readLong(),actual=Mathf.rand.nextLong();
                if(rand!=actual)diff("rand",rand,actual);
                Groups.isClearing=true;
                Groups.bullet.clear();
                Groups.unit.clear();
                Groups.isClearing=false;
            }
            if(in.read()!=-1)throw new AssertionError("Trailing plasma records");
        }
        opening();
        System.out.println("Launched=" + shots + " carriers=" + carrierLocks + " empty=" + emptyLocks
            + " alternate=" + alternate + " shooting=" + carrierFire);
        if (failed != 0 || shots != 56 || carrierLocks != 1656 || emptyLocks != 0
                || alternate != 660 || carrierFire != 2316)
            throw new AssertionError("Plasma differences=" + failed);
        System.out.println("OK Navanax plasma build="+Version.buildString()+" ticks=2940");
    }
}
