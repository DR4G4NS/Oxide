import arc.Events;
import arc.math.Mathf;
import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.EventType;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.defense.BaseShield.BaseShieldBuild;

/** Exercise the editor projectors with real projectiles, units and power outages. */
public final class CheckBaseShields {
    static int ticks,absorbed,pushed,killed,falling,snapshots,reloads;
    static BaseShieldBuild place(int id) {
        var tile=Vars.world.tile(64,64);
        tile.setAir();
        tile.setBlock(Vars.content.block(id),Team.sharded,0);
        tile.build.updateProximity();
        return (BaseShieldBuild)tile.build;
    }
    static void run(DataInputStream in)throws Exception{
        Groups.clear();
        Vars.world.resize(128,128).fill();
        for(int y=0;y<128;y++)for(int x=0;x<128;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Events.fire(new EventType.WorldLoadEvent());
        Groups.resize(-250,-250,1524,1524);
        int block=in.readShort();
        var shield=place(block);
        shield.broken=in.readBoolean();
        Time.time=0;
        Time.setInternalTime(0);
        for(int tick=1;tick<=720;tick++){
            Groups.updatePooling();
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            Vars.state.updateId++;
            shield.power.status=in.readFloat();
            shield.enabled=in.readBoolean();
            var u=Vars.content.unit(in.readShort()).create(Team.get(in.readUnsignedByte()));
            u.set(in.readFloat(),in.readFloat());
            u.vel.set(in.readFloat(),in.readFloat());
            u.add();
            Vars.state.teams.updateTeamStats();
            CheckForce.label="base shield="+block+" tick="+tick+" unit="+u.type;
            Groups.isClearing=true;
            Groups.bullet.clear();
            Groups.isClearing=false;
            Groups.bullet.tree().clear();
            var shots=new Bullet[5];
            for(int n=0;n<shots.length;n++){
                var shot=shots[n]=Bullet.create();
                shot.type=Vars.content.bullet(in.readShort());
                shot.team=Team.get(in.readUnsignedByte());
                shot.set(in.readFloat(),in.readFloat());
                shot.damage=10f;
                shot.hitSize=shot.type.hitSize;
                shot.lifetime=shot.type.lifetime;
                if(shot.type.absorbable)shot.add();
                else Groups.bullet.add(shot);
            }
            Groups.bullet.updatePhysics();
            Mathf.rand.setSeed(242);
            shield.update();
            CheckForce.same("radius",in.readFloat(),shield.radius());
            for(var b:shots){
                if(in.readBoolean()!=b.absorbed)CheckForce.mismatch("bullet "+b.type.id,!b.absorbed,b.absorbed);
                if(b.absorbed)absorbed++;
            }
            boolean alive=in.readBoolean();
            if(alive==u.dead)CheckForce.mismatch("dead",!alive,u.dead);
            if(alive){
                CheckForce.same("x",in.readFloat(),u.x);
                CheckForce.same("y",in.readFloat(),u.y);
                CheckForce.same("vx",in.readFloat(),u.vel.x);
                CheckForce.same("vy",in.readFloat(),u.vel.y);
                CheckForce.same("rng",in.readFloat(),Mathf.rand.nextFloat());
                if(u.vel.isZero())pushed++;
            }else{
                boolean falls=in.readBoolean();
                if(falls!=u.isAdded())CheckForce.mismatch("falling",falls,u.isAdded());
                if(u.isAdded())falling++;
                killed++;
            }
            if(u.isAdded())u.remove();
            byte[] body=in.readNBytes(in.readUnsignedShort());
            var out=new ByteArrayOutputStream();
            shield.writeSync(new Writes(new DataOutputStream(out)));
            if(!Arrays.equals(body,out.toByteArray())){
                var hex=HexFormat.of();
                CheckForce.mismatch("body",hex.formatHex(body),hex.formatHex(out.toByteArray()));
            }
            if(tick%120==0){
                var bytes=new DataInputStream(new ByteArrayInputStream(body));
                if(tick==360){
                    shield=place(block);
                    shield.readAll(new Reads(bytes),shield.version());
                    reloads++;
                }else shield.readSync(new Reads(bytes),shield.version());
                if(bytes.available()!=0)throw new AssertionError("trailing snapshot");
                snapshots++;
            }
            ticks++;
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"base.bin"))))){
            for(int i=0;i<4;i++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing trace");
        }
        if(CheckForce.errors!=0)throw new AssertionError("shield mismatch "+CheckForce.errors);
        System.out.printf("OK base shields build=%s ticks=%d absorbed=%d pushed=%d killed=%d falling=%d snapshots=%d reloads=%d%n",
            Version.buildString(),ticks,absorbed,pushed,killed,falling,snapshots,reloads);
    }
}
