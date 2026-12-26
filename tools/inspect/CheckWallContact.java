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
        int cases=0, reflected=0, lightning=0;
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("wall-hits.bin")))){
            while(in.available()>0){
                int block=in.readShort();
                float x=in.readFloat(), y=in.readFloat(), damage=in.readFloat();
                long seed=in.readLong();
                int ticks=in.readInt();
                float hp=in.readFloat(), shield=in.readFloat();
                int children=in.readInt();
                boolean alive=in.readBoolean();
                String at="wall="+block+" damage="+damage+" seed="+seed;
                Time.clear();
                Groups.bullet.clear();
                tile.setAir();
                tile.setBlock(Vars.content.block(block), Team.crux,0);
                var wall=tile.build;
                if(wall.power!=null) wall.power.status=1f;
                wall.efficiency=wall.potentialEfficiency=1f;
                Mathf.rand.setSeed(seed);
                var b=Vars.content.bullet(6).create(null,Team.sharded,x,y,Angles.angle(x,y,128,128),damage,1f,1f,null,null,128,128);
                int tick=0;
                while(b.isAdded() && b.team==Team.sharded && ++tick<=60){
                    b.updateLastPosition();
                    b.update();
                }
                check(at,"tick",ticks,tick);
                check(at,"hp",hp,wall.health);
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

    public static void main(String[] args) throws IOException {
        Version.init();
        CheckTerrain.init();
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        hits(Path.of(args[0]));
        charge(Path.of(args[0]));
        if(differences!=0) throw new AssertionError("Wall differences="+differences);
        System.out.println("OK Wall contacts and shield sync build="+Version.buildString());
    }
}
