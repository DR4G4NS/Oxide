import arc.Core;
import arc.Events;
import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.entities.units.AIController;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.*;

/** Runs actual Unit.kill, Unit.update, queued effects and FireBulletType in
 * the selected headless JAR. Isolate the wave schedule by keeping targets
 * stationary and sampling bullet creation before flight and collisions. */
public final class CheckDeath {
    static Unit victim;
    static Building wall;
    static int seen, total, mismatches;
    static String where;

    static void near(String field, float rust, float jar, float tolerance) {
        if (!(Math.abs(rust-jar)<=tolerance)) {
            if (mismatches++ < 10) System.err.println(where+" "+field+" Oxide="+rust+" JAR="+jar);
        }
    }

    static Unit setup(int kind) {
        Time.clear();
        Groups.bullet.clear();
        seen=0;
        victim.health=2500f;
        victim.vel.setZero();
        if (Vars.world.build(16,18)==null) Vars.world.tile(16,18).setBlock(Blocks.copperWall,Team.crux,0);
        wall=Vars.world.build(16,18);
        wall.health=320f;
        Unit source=Vars.content.unit(kind).create(Team.sharded);
        source.controller(new AIController(){ @Override public void updateUnit(){} });
        source.set(128f,128f);
        source.add();
        return source;
    }

    static void kill(Unit u) {
        Vars.state.teams.updateTeamStats();
        Mathf.rand.setSeed(1111);
        u.kill();
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        if (!u.dead) throw new AssertionError("Source alive");
    }

    static void sample(DataInputStream data) throws IOException {
        near("hp", data.readFloat(),victim.health,0.0005f);
        near("vx", data.readFloat(),victim.vel.x,0.000001f);
        near("vy", data.readFloat(),victim.vel.y,0.000001f);
        near("wall",data.readFloat(),wall.dead?0f:wall.health,0.0001f);
        int count=data.readInt();
        near("bullet count",count,Groups.bullet.size(),0f);
        for(int index=seen;index<count;index++) {
            int type=data.readShort();
            if(index>=Groups.bullet.size()) {data.skipNBytes(24);continue;}
            Bullet b=Groups.bullet.index(index);
            near("bullet type",type,b.type.id,0f);
            near("damage",data.readFloat(),b.damage,0.00001f);
            near("lifetime",data.readFloat(),b.lifetime,0.00001f);
            near("x",data.readFloat(),b.x,0.00005f);
            near("y",data.readFloat(),b.y,0.00005f);
            near("vx",data.readFloat(),b.vel.x,0.000002f);
            near("vy",data.readFloat(),b.vel.y,0.000002f);
            total++;
        }
        seen=count;
    }

    static void inventory(Path dir) throws IOException {
        int cases=0;
        try(var data=new DataInputStream(Files.newInputStream(dir.resolve("unit-death.bin")))) {
            for(int mode=0;mode<3;mode++){
                Vars.state.rules.damageExplosions=mode!=1;
                Vars.state.rules.unitCrashDamageMultiplier=mode==2?0f:1f;
                for(int item=0;item<22;item++) for(int amount:new int[]{1,5,30,60}){
                    Unit u=setup(0);
                    u.stack.set(Vars.content.item(item),amount);
                    kill(u);
                    if(u.isAdded()) throw new AssertionError("Ground unit still added");
                    for(int tick=1;tick<=24;tick++){
                        where="mode="+mode+" item="+item+" amount="+amount+" tick="+tick;
                        Time.update();
                        sample(data);
                    }
                    cases++;
                }
            }
            if(data.read()!=-1) throw new AssertionError("Trailing inventory data");
        }
        if(mismatches!=0) throw new AssertionError("Inventory differences="+mismatches);
        System.out.println("OK Unit.kill inventories="+cases+" ticks=24 projectiles="+total);
    }

    static void flight(Path dir) throws IOException {
        try(var data=new DataInputStream(Files.newInputStream(dir.resolve("unit-impact.bin")))){
            for(int mode=0;mode<8;mode++){
                Vars.state.rules.unitPayloadsExplode=mode>=4;
                Vars.state.rules.damageExplosions=mode!=6;
                Vars.state.rules.unitCrashDamageMultiplier=mode==7?0f:1f;
                Unit u=setup(mode<=1?15:24);
                u.elevation=1f;
                if(mode==1) u.vel.x=0.25f;
                if(mode>=2){
                    Payload payload;
                    if(mode==2 || mode==4){
                        Unit passenger=UnitTypes.dagger.create(Team.sharded);
                        passenger.stack.set(Items.blastCompound,10);
                        payload=new UnitPayload(passenger);
                    }else{
                        BuildPayload cargo=new BuildPayload(Blocks.container,Team.sharded);
                        cargo.build.items.add(Items.blastCompound,10);
                        payload=cargo;
                    }
                    payload.set(u.x,u.y,0f);
                    ((Payloadc)u).payloads().add(payload);
                }
                kill(u);
                for(int tick=1;tick<=80;tick++){
                    where="flight mode="+mode+" tick="+tick;
                    Time.update();
                    if(u.isAdded()) u.update();
                    boolean falling=data.readBoolean();
                    if(falling!=u.isAdded()) throw new AssertionError(where+" isAdded="+u.isAdded()+" elevation="+u.elevation);
                    if(falling){
                        near("elevation",data.readFloat(),u.elevation,0.000001f);
                        near("position",data.readFloat(),u.x,0.00005f);
                    }
                    sample(data);
                }
            }
            if(data.read()!=-1) throw new AssertionError("Trailing impact data");
        }
        if(mismatches!=0) throw new AssertionError("Impact differences="+mismatches);
        System.out.println("OK aircraft impacts cases=8 ticks=80");
    }

    static void fire(Path dir) throws IOException {
        Time.clear();
        Groups.bullet.clear();
        Mathf.rand.setSeed(1111);
        Bullet shot=Bullets.fireball.create(null,Team.derelict,128f,128f,Mathf.random(360f));
        try(var data=new DataInputStream(Files.newInputStream(dir.resolve("fireball.bin")))){
            for(int tick=1;tick<=40;tick++){
                where="fire tick="+tick;
                shot.update();
                if(shot.isAdded()!=(tick<40)) throw new AssertionError(where+" added="+shot.isAdded());
                if(shot.isAdded()){
                    near("x",data.readFloat(),shot.x,0.00012f);
                    near("y",data.readFloat(),shot.y,0.00012f);
                }
                int count=data.readInt();
                int fires=0;
                for (Tile tile:Vars.world.tiles) if (mindustry.entities.Fires.get(tile)!=null) fires++;
                near("fires",count,fires,0f);
                for(int i=0;i<count;i++){
                    int pos=data.readInt();
                    if(mindustry.entities.Fires.get(Vars.world.tile(pos))==null) throw new AssertionError(where+" tile="+pos);
                }
            }
            if(data.read()!=-1) throw new AssertionError("Trailing fire data");
        }
        if(mismatches!=0) throw new AssertionError("Fire differences="+mismatches);
        System.out.println("OK fireball trajectory and ignition ticks=40");
    }

    static void init() {
        CheckTerrain.init();
        Core.app=new arc.mock.MockApplication();
        for(int y=0;y<32;++y) for(int x=0;x<32;++x) Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Vars.emptyTile=Vars.world.tile(0,0);
        Events.fire(new EventType.WorldLoadEvent());
        victim=UnitTypes.dagger.create(Team.crux);
        victim.set(140f,128f);
        victim.add();
    }

    public static void main(String[] args) throws IOException {
        init();
        Path dir=Path.of(args[0]);
        inventory(dir);
        flight(dir);
        fire(dir);
        CheckDeathTraffic.run(dir);
    }
}
