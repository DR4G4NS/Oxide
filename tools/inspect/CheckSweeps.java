import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.entities.bullet.BulletType;
import mindustry.game.Team;
import mindustry.gen.*;

/** Exercise the stock team trees, movement history and bullet collision pass.
 * Keep the recorded contacts isolated from damage and knockback. */
public final class CheckSweeps {
    static final class Recorder extends BulletType {
        final float[] x=new float[128], y=new float[128];
        int count;

        @Override public void hit(Bullet b,float px,float py) {
            x[count]=px;
            y[count++]=py;
        }

        @Override public void hitEntity(Bullet b,Hitboxc unit,float health) {}
    }

    static boolean same(float x,float y) {
        return Float.floatToIntBits(x)==Float.floatToIntBits(y);
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        var type=new Recorder();
        type.pierce=true;
        type.pierceCap=-1;
        int contacts=0,multiple=0,shots=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"sweeps.bin"))))){
            for(int group=0;group<5;group++){
                Groups.clear();
                Time.clear();
                Vars.world.resize(40,40).fill();
                Groups.resize(-48,-48,416,416);
                Vars.state.rules.waves=false;
                var units=new Unit[in.readUnsignedByte()];
                for(int i=0;i<units.length;i++){
                    var u=Vars.content.unit(in.readShort()).create(Team.get(in.readUnsignedByte()));
                    u.id=700+i;
                    u.set(160f,160f);
                    u.add();
                    units[i]=u;
                }
                var b=Bullet.create();
                b.type=type;
                b.team=Team.sharded;
                b.set(160,160);
                b.add();
                for(int tick=0;tick<360;tick++){
                    for(var u:units)u.set(in.readFloat(),in.readFloat());
                    Vars.state.teams.updateTeamStats();
                    Groups.unit.updatePhysics();
                    for(var u:units){
                        u.set(in.readFloat(),in.readFloat());
                        u.elevation=in.readFloat();
                    }
                    for(int shot=0;shot<8;shot++){
                        type.count=0;
                        b.collided.clear();
                        b.hitSize=in.readFloat();
                        type.collidesAir=in.readBoolean();
                        type.collidesGround=in.readBoolean();
                        b.set(in.readFloat(),in.readFloat());
                        b.updateLastPosition();
                        b.set(in.readFloat(),in.readFloat());
                        Groups.bullet.collide();
                        int count=in.readUnsignedByte();
                        String label="units="+units.length+" tick="+tick+" shot="+shot;
                        if(count!=type.count || count!=b.collided.size)
                            throw new AssertionError(label+" Oxide="+count+" JAR="+b.collided);
                        for(int i=0;i<count;i++){
                            int id=in.readInt();
                            float x=in.readFloat(),y=in.readFloat();
                            if(b.collided.get(i)!=id || !same(x,type.x[i]) || !same(y,type.y[i]))
                                throw new AssertionError(label+" hit="+i+" Oxide="+id+"@"+x+","+y+
                                    " JAR="+b.collided.get(i)+"@"+type.x[i]+","+type.y[i]);
                        }
                        contacts+=count;
                        if(count>1)multiple++;
                        shots++;
                    }
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing contacts");
        }
        System.out.println("OK moving contacts build="+Version.buildString()+
            " shots="+shots+" contacts="+contacts+" multiple="+multiple);
    }
}
