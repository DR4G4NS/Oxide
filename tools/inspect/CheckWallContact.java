import arc.math.Angles;
import arc.math.Mathf;
import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Groups;
import mindustry.world.blocks.defense.ShieldWall.ShieldWallBuild;

/** Exercise Bullet.update against actual blocks, then read complete shield-wall sync bodies. */
public final class CheckWallContact {
    static int differences;
    static void check(String where, String key, double expected, double actual) {
        if(!Double.isFinite(expected) || !Double.isFinite(actual) || Math.abs(expected-actual)>0.0001) {
            if(++differences<16) System.err.println(where+" "+key+" Rust="+expected+" JAR="+actual);
        }
    }

    static void hits(Path dir) throws IOException {
        var tile=Vars.world.tile(16,16);
        var coreTile=Vars.world.tile(20,20);
        coreTile.setBlock(mindustry.content.Blocks.coreShard,Team.sharded,0);
        int cases=0, reflected=0, lightning=0;
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("wall-hits.bin")))){
            while(in.available()>0){
                int block=in.readShort();
                float x=in.readFloat(), y=in.readFloat(), damage=in.readFloat();
                long seed=in.readLong();
                int ticks=in.readInt();
                float hp=in.readFloat(), shield=in.readFloat(), core=in.readFloat();
                int children=in.readInt();
                boolean alive=in.readBoolean();
                String at="wall="+block+" damage="+damage+" seed="+seed;
                Time.clear();
                Groups.bullet.clear();
                tile.setAir();
                tile.setBlock(Vars.content.block(block), Team.crux,0);
                var wall=tile.build;
                coreTile.build.health=1100;
                if(wall.power!=null) wall.power.status=1f;
                wall.efficiency=wall.potentialEfficiency=1f;
                Mathf.rand.setSeed(seed);
                var b=Vars.content.bullet(6).create(null,Team.sharded,x,y,Angles.angle(x,y,128,128),damage,1f,1f,null,null,128,128);
                int tick=0;
                while(b.isAdded() && b.team==Team.sharded && ++tick<=60){
                    Groups.bullet.updatePhysics();
                    Groups.bullet.update();
                }
                check(at,"tick",ticks,tick);
                check(at,"hp",hp,wall.health);
                check(at,"core",core,coreTile.build.health);
                check(at,"shield",shield,wall instanceof ShieldWallBuild w ? w.shield : 0f);
                int spawned=Groups.bullet.size()-(b.isAdded()?1:0);
                check(at,"bolts",children,spawned);
                lightning+=spawned;
                if(b.isAdded()!=alive && ++differences<16) System.err.println(at+" reflected="+alive+"/"+b.isAdded());
                if(alive){
                    check(at,"team",Team.crux.id,b.team.id);
                    if(b.owner!=wall && ++differences<16) System.err.println(at+" wrong owner");
                    check(at,"x",in.readFloat(),b.x);
                    check(at,"y",in.readFloat(),b.y);
                    check(at,"vx",in.readFloat(),b.vel.x);
                    check(at,"vy",in.readFloat(),b.vel.y);
                    check(at,"age",in.readFloat(),b.time);
                    ++reflected;
                }
                long rand=in.readLong();
                if(rand!=Mathf.rand.nextLong() && ++differences<16) System.err.println(at+" RNG mismatch");
                ++cases;
            }
            if(in.read()!=-1 || cases!=480) throw new AssertionError("Incomplete wall trace "+cases);
        }
        tile.setAir();
        System.out.println("Wall impacts="+cases+" reflected="+reflected+" lightning segments="+lightning);
    }

    static void charge(Path dir) throws IOException {
        var tile=Vars.world.tile(16,16);
        tile.setBlock(Vars.content.block(244),Team.crux,0);
        var wall=(ShieldWallBuild)tile.build;
        var clientTile=Vars.world.tile(23,23);
        clientTile.setBlock(wall.block,Team.crux,0);
        var client=(ShieldWallBuild)clientTile.build;
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("shield-wall.bin")))){
            for(int tick=1;tick<=1440;tick++){
                String at="tick="+tick;
                float efficiency=in.readFloat(), damage=in.readFloat();
                wall.efficiency=wall.potentialEfficiency=wall.power.status=efficiency;
                wall.updateTile();
                if(damage>0f) wall.damage(damage);
                check(at,"hp",in.readFloat(),wall.health);
                check(at,"shield",in.readFloat(),wall.shield);
                check(at,"timer",in.readFloat(),wall.breakTimer);
                if(tick%360==0){
                    var frame=new DataInputStream(new ByteArrayInputStream(in.readNBytes(in.readInt())));
                    client.readSync(Reads.get(frame),client.version());
                    check(at,"client.hp",client.health,wall.health);
                    check(at,"client.shield",client.shield,wall.shield);
                    check(at,"client.power",client.power.status,wall.power.status);
                    if(frame.read()!=-1) throw new AssertionError("Unread shield wall bytes");
                }
            }
            if(in.read()!=-1) throw new AssertionError("Trailing shield trace bytes");
        }
        System.out.println("ShieldWall.update ticks=1440 sync=4");
    }

    static void mines(Path dir) throws IOException {
        int cases=0,triggered=0;
        var tile=Vars.world.tile(16,16);
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("mine-hits.bin")))){
            while(in.available()>0){
                Groups.isClearing=true;
                Groups.bullet.clear();
                Groups.unit.clear();
                Groups.isClearing=false;
                Time.clear();
                float now=in.readFloat();
                Time.time=now;
                Time.setInternalTime(now);
                var u=Vars.content.unit(in.readShort()).create(Team.crux);
                u.elevation=in.readFloat();
                float dx=in.readFloat();
                String label="clock="+now+" dx="+dx+" type="+u.type.name;
                u.set(128+dx,128);
                u.add();
                u.health=500;
                u.updateLastPosition();
                tile.setAir();
                tile.setBlock(mindustry.content.Blocks.shockMine,Team.sharded,0);
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                Mathf.rand.setSeed(1111);
                if(u.isGrounded()&&!u.type.hovering&&u.tileOn()==tile) tile.build.unitOn(u);
                if(tile.build.health<50f) ++triggered;
                check(label,"mine",in.readFloat(),tile.build.health);
                check(label,"launched",in.readInt(),Groups.bullet.size());
                Groups.bullet.updatePhysics();
                Groups.bullet.update();
                Groups.bullet.collide();
                check(label,"unit",in.readFloat(),u.health);
                check(label,"surviving",in.readInt(),Groups.bullet.size());
                if(in.readLong()!=Mathf.rand.nextLong() && ++differences<16) System.err.println(label+" RNG mismatch");
                ++cases;
            }
        }
        if(cases!=140||triggered!=16) throw new AssertionError("Mine coverage "+cases+"/"+triggered);
        System.out.println("ShockMine contacts="+cases+" triggered="+triggered);
    }

    // Drive only the contact phase so that a killed unit cannot mask later triggers.
    static void wear(Path dir) throws IOException {
        Vars.logic=new mindustry.core.Logic();
        var tile=Vars.world.tile(16,16);
        var plans=Team.sharded.data().plans;
        int cases=0, samples=0, triggers=0, lost=0, queued=0;
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("mine-wear.bin")))){
            while(in.available()>0){
                Groups.isClearing=true;
                Groups.unit.clear();
                Groups.isClearing=false;
                Time.clear();
                Vars.state.rules.blockHealthMultiplier=in.readFloat();
                Vars.state.rules.teams.get(Team.sharded).blockHealthMultiplier=in.readFloat();
                Vars.state.rules.ghostBlocks=in.readBoolean();
                var u=Vars.content.unit(in.readShort()).create(Team.crux);
                u.set(128f,128f);
                u.elevation=0;
                u.add();
                u.updateLastPosition();
                tile.setAir();
                plans.clear();
                tile.setBlock(mindustry.content.Blocks.shockMine,Team.sharded,0);
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                for(int step=0;step<71;++step){
                    int now=in.readInt();
                    Time.setInternalTime(now);
                    Time.time=now;
                    Groups.isClearing=true;
                    Groups.bullet.clear();
                    Groups.isClearing=false;
                    u.team=now==161?Team.sharded:Team.crux;
                    if(tile.build!=null){
                        tile.build.enabled=now!=160;
                        if(u.isGrounded()&&!u.type.hovering&&u.tileOn()==tile) tile.build.unitOn(u);
                        if(tile.build==null) ++lost;
                    }
                    if(!Groups.bullet.isEmpty()) ++triggers;
                    String label="wear="+cases+" clock="+now+" unit="+u.type.name;
                    check(label,"health",in.readFloat(),tile.build==null?0:tile.build.health);
                    check(label,"bolts",in.readInt(),Groups.bullet.size());
                    check(label,"recent",in.readByte(),tile.build!=null&&tile.build.wasRecentlyDamaged()?1:0);
                    check(label,"plans",in.readInt(),plans.size);
                    check(label,"pending",in.readShort(),plans.isEmpty()?-1:plans.first().block.id);
                    ++samples;
                }
                queued+=plans.size;
                ++cases;
            }
        }
        if(cases!=28 || samples!=1988 || triggers!=248 || lost!=28 || queued!=14)
            throw new AssertionError("Mine wear coverage "+cases+"/"+samples+"/"+triggers+"/"+lost+"/"+queued);
        System.out.println("Mine wear cases="+cases+" samples="+samples+" triggers="+triggers+" lost="+lost+" queued="+queued);
    }

    public static void main(String[] args) throws IOException {
        Version.init();
        CheckTerrain.init();
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        hits(Path.of(args[0]));
        charge(Path.of(args[0]));
        mines(Path.of(args[0]));
        wear(Path.of(args[0]));
        if(differences!=0) throw new AssertionError("Wall differences="+differences);
        System.out.println("OK Wall contacts and shield sync build="+Version.buildString());
    }
}
