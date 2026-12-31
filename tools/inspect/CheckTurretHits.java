import arc.math.Mathf;
import arc.math.Rand;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.content.Blocks;
import mindustry.world.blocks.payloads.BuildPayload;
import mindustry.content.UnitTypes;
import mindustry.world.blocks.defense.turrets.*;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;
import mindustry.world.blocks.defense.turrets.ContinuousTurret.ContinuousTurretBuild;

/** Exercise real autonomous targeting, BulletComp updates and collisions. */
public final class CheckTurretHits {
    static int block,ammo,tick,failed,shots,hits,bodies;
    static int disabled, locked, queued, shooting;
    static DataInputStream in;
    static final Set<String> seen=new LinkedHashSet<>();
    static void same(String key,float expected,float actual){
        if(Math.abs(expected-actual)<=0.0006f)return;
        ++failed;
        if(seen.add(ammo+"/"+key)&&seen.size()<110)
            System.err.println(block+"/"+ammo+" tick="+tick+" "+key+" Rust="+expected+" JAR="+actual);
    }
    static void check(String key,float actual) throws IOException{same(key,in.readFloat(),actual);}
    static void refill(TurretBuild t,int id){
        if(id<0)return;
        var l=Vars.content.liquid(id);
        float amount=t.block.liquidCapacity-t.liquids.get(l);
        if(amount>0)t.liquids.add(l,amount);
    }
    static int carrierTurns, loadedTurns, carrierLocks, emptyLocks, carrierFire, carrierBursts;
    static void run(boolean interrupted, int builder) throws Exception{
        block=in.readShort();
        int item=in.readShort(),liquid=in.readShort();
        ammo=in.readShort();
        int fuel=in.readShort();
        var tile=Vars.world.tile(16,16);
        var b=(Turret)Vars.content.block(block);
        if (interrupted && b.noUpdateDisabled)
            throw new AssertionError("unexpected disabled update policy on " + b.name);
        tile.setBlock(b,Team.sharded,0);
        var t=(TurretBuild)tile.build;
        t.placed();
        t.health=320;
        var targetType = builder < 0 ? (b.targetGround ? UnitTypes.dagger : UnitTypes.flare) : Vars.content.unit(builder);
        var u = targetType.create(Team.crux);
        var cargo = builder < 0 ? null : new BuildPayload(Vars.content.block(216), Team.crux);
        u.set(t.x+40,t.y);u.id=43;u.add();u.updateLastPosition();
        u.health=100000;u.shield=9;
        Time.clear();Time.time=240;Time.setInternalTime(240);
        Mathf.rand.setSeed(1111);
        var bolt = mindustry.entities.Lightning.class.getDeclaredField("lastSeed");
        bolt.setAccessible(true);
        bolt.setInt(null,0);
        int previous = 0;
        for(tick=1;tick<=(builder < 0 ? 540 : 180);tick++){
            Time.update();
            boolean loaded = builder >= 0 && in.readBoolean();
            if (builder >= 0) {
                var payloads = (Payloadc)u;
                payloads.payloads().clear();
                if (loaded) payloads.addPayload(cargo);
            }
            float power=in.readFloat();
            float x=in.readFloat(),y=in.readFloat();
            u.set(x,y);u.vel.setZero();u.updateLastPosition();u.deltaX=u.deltaY=0;
            if(t.power!=null)t.power.status=power;
            if(item>=0){
                var it=Vars.content.item(item);
                while(t.acceptItem(t,it))t.handleItem(t,it);
            }
            refill(t,liquid);refill(t,fuel);
            if(b instanceof LaserTurret)refill(t,3);
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            t.heatReq=Math.max(b.heatRequirement,0);
            t.enabled = !interrupted || !(tick <= 28 || tick >= 77 && tick <= 101
                || tick >= 188 && tick <= 217 || tick >= 252 && tick <= 290
                || tick >= 349 && tick <= 372 || tick >= 416 && tick <= 443);
            t.updateConsumption();
            t.updateTile();
            Groups.bullet.updatePhysics();Groups.bullet.update();Groups.bullet.collide();
            same("lock",in.readBoolean()?1:0,t.target==null?0:1);
            if (builder >= 0) {
                carrierTurns++;
                if (loaded) loadedTurns++;
                if (t.target != null) {
                    if (t.target != u) throw new AssertionError("foreign turret target");
                    carrierLocks++;
                    if (!loaded) emptyLocks++;
                }
                if (t.isShooting) carrierFire++;
                if (t.totalShots > previous) carrierBursts++;
                previous = t.totalShots;
            }
            if (interrupted || builder >= 0) {
                same("shooting", in.readBoolean() ? 1 : 0, t.isShooting ? 1 : 0);
                same("queued", in.readInt(), t.queuedBullets);
                check("charge", t.charge);
                check("optional", t.optionalEfficiency);
                if (!t.enabled) {
                    disabled++;
                    if (t.target != null) locked++;
                    if (t.queuedBullets > 0) queued++;
                    if (t.isShooting) shooting++;
                }
            }
            check("angle",t.rotation);
            check("length",t instanceof ContinuousTurretBuild c?c.lastLength:0);
            check("reload",t.reloadCounter);
            check("warmup",t.shootWarmup);check("eff",t.efficiency);check("potential",t.potentialEfficiency);
            check("aimX",t.targetPos.x);check("aimY",t.targetPos.y);
            check("health",u.health);check("shield",u.shield);
            check("liquid",t.liquids==null?0:t.liquids.currentAmount());
            same("shots",in.readInt(),t.totalShots);
            int count=in.readInt();
            same("bodies",count,Groups.bullet.size());
            for(int index=0;index<count;index++){
                int type=in.readShort();
                float px=in.readFloat(),py=in.readFloat(),age=in.readFloat(),vx=in.readFloat(),vy=in.readFloat();
                if(index>=Groups.bullet.size())continue;
                var q=Groups.bullet.index(index);
                same("type",type,q.type.id);
                same("x",px,q.x);same("y",py,q.y);same("age",age,q.time);
                same("vx",vx,q.vel.x);same("vy",vy,q.vel.y);
                bodies++;
            }
            if(in.readLong()!=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong())same("random",1,0);
            if(tick==1||tick%90==0){
                byte[] expected=in.readNBytes(in.readInt());
                var raw=new ByteArrayOutputStream();
                t.writeSync(arc.util.io.Writes.get(new DataOutputStream(raw)));
                int diff=Arrays.mismatch(expected,raw.toByteArray());
                if(diff!=-1) {
                    ++failed;
                    if(seen.add(ammo+"/bytes") && seen.size()<110)
                        System.err.println(block+"/"+ammo+" bytes at "+diff+" tick="+tick+" Rust="+HexFormat.of().formatHex(expected)+" JAR="+HexFormat.of().formatHex(raw.toByteArray()));
                }
            }
        }
        shots+=t.totalShots;
        if(u.health<100000)hits++;
        Groups.isClearing=true;Groups.bullet.clear();Groups.unit.clear();Groups.isClearing=false;
        tile.setAir();
        for(var cell:Vars.world.tiles){
            if(mindustry.entities.Fires.get(cell)!=null)mindustry.entities.Fires.remove(cell);
            if(mindustry.entities.Puddles.get(cell)!=null)mindustry.entities.Puddles.get(cell).remove();
        }
    }
    // A power turret with a completed reload can spend it while disabled.
    // The --dock clients read the world before the processor adds the wall.
    static void disabledLancer(Path directory) throws Exception {
        Vars.state = new mindustry.core.GameState();
        Vars.state.rules.waves = true;
        Vars.state.rules.waveTeam = Team.crux;
        Vars.indexer = new mindustry.ai.BlockIndexer();
        Vars.world.resize(40, 40).fill();
        var gun = Vars.world.tile(16, 10);
        gun.setBlock(Blocks.lancer, Team.sharded, 0);
        var t = (TurretBuild)gun.build;
        t.placed();
        t.enabled = false;
        t.reloadCounter = 80;
        t.rotation = 90;
        var wall = Vars.world.tile(16, 25);
        Time.clear();
        Time.time = 240;
        Time.setInternalTime(240);
        var path = directory.resolve("disabled-lancer-" + Version.buildString() + ".bin");
        block = Blocks.lancer.id;
        ammo = -1;
        try (var stream = new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))) {
            in = stream;
            for (tick = 1; tick <= 480; tick++) {
                Time.update();
                if (tick == 90) {
                    wall.setBlock(Blocks.thoriumWallLarge, Team.crux, 0);
                    wall.build.placed();
                    Vars.indexer.addIndex(wall);
                }
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                t.update();
                Groups.bullet.updatePhysics();
                Groups.bullet.update();
                Groups.bullet.collide();
                if (t.enabled) throw new AssertionError("unexpected Lancer activation");
                same("lock", in.readBoolean() ? 1 : 0, t.target == null ? 0 : 1);
                same("queued", in.readInt(), t.queuedBullets);
                same("shots", in.readInt(), t.totalShots);
                check("reload", t.reloadCounter);
                check("eff", t.efficiency);
                check("charge", t.charge);
                check("angle", t.rotation);
                check("wall", wall.build == null ? 0 : wall.build.health);
            }
            if (in.read() != -1 || t.totalShots != 1 || wall.build.health != 3165f)
                throw new AssertionError("disabled Lancer timeline");
        }
    }

    static void carriers(Path directory) throws Exception {
        int oldShots = shots, oldHits = hits, oldBodies = bodies;
        for (int kind = 58; kind <= 60; kind++) {
            Vars.state = new mindustry.core.GameState();
            Vars.state.rules.unitCap = 1000;
            Vars.world.resize(128, 128).fill();
            var path = directory.resolve("turret-hits-cargo-" + kind + "-" + Version.buildString() + ".bin");
            try (var stream = new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))) {
                in = stream;
                for (int i = 0; i < 64; i++) run(false, kind);
                if (in.read() != -1) throw new AssertionError("trailing carrier data");
            }
        }
        String summary = " ticks=" + carrierTurns + " loaded=" + loadedTurns + " locks=" + carrierLocks
            + " empty=" + emptyLocks + " shooting=" + carrierFire + " bursts=" + carrierBursts
            + " shots=" + (shots - oldShots) + " hits=" + (hits - oldHits) + " bodies=" + (bodies - oldBodies);
        if (failed != 0 || carrierTurns != 34560 || loadedTurns != 25536 || carrierLocks != 7362
                || emptyLocks != 0 || carrierFire != 6486 || carrierBursts != 945
                || shots - oldShots != 1620 || hits - oldHits != 102 || bodies - oldBodies != 39632)
            throw new AssertionError("cargo turret differences " + failed + summary);
        System.out.println("OK turret cargo" + summary);
    }

    public static void main(String[] args) throws Exception{
        Version.init();CheckTerrain.init();
        String full = null;
        for (String scenario : new String[]{"128", "40", "interrupted"}) {
            boolean interrupted = scenario.equals("interrupted");
            int side = interrupted ? 128 : Integer.parseInt(scenario);
            // A team owns its own quadtree. Discard the cached bounds
            // before moving the same target beyond the smaller world.
            Vars.state = new mindustry.core.GameState();
            Vars.state.rules.unitCap = 1000;
            Vars.world.resize(side, side).fill();
            var path=Path.of(args[0],"turret-hits-"+scenario+"-"+Version.buildString()+".bin");
            try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
                in=stream;
                for(int i=0;i<(side==128?64:3);i++){
                    run(interrupted, -1);
                    if (side==40 && block!=357) throw new AssertionError("missing Swarmer");
                }
                if(in.read()!=-1)throw new AssertionError("trailing hit data");
            }
            if(side==128 && !interrupted)full="ticks="+(64*540)+" shots="+shots+" hits="+hits+" bodies="+bodies;
        }
        disabledLancer(Path.of(args[0]));
        String pause = " interrupted=" + (64 * 540) + " disabled=" + disabled + " locked=" + locked
            + " queued=" + queued + " shooting=" + shooting;
        if (disabled != 64 * 174 || failed != 0)
            throw new AssertionError("turret hits differences " + failed + pause);
        System.out.println("OK turret hits build="+Version.buildString()+" "+full+" smallTicks="+(3*540)+pause+" totalShots="+shots+" totalBodies="+bodies+" disabledLancer=480");
        carriers(Path.of(args[0]));
    }
}
