import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.UnitTypes;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Groups;

/** The flight pass can emit interval children before the unit collision pass. */
public final class CheckBurst {
    static void reign(Path dir) throws IOException {
        Groups.isClearing=true;
        Groups.unit.clear();
        Groups.bullet.clear();
        Groups.isClearing=false;
        Time.time=300f;
        Time.setInternalTime(300);
        var alpha=UnitTypes.alpha.create(Team.sharded);
        alpha.set(138,122);
        alpha.add();
        alpha.health=1000;
        alpha.updateLastPosition();
        var tile=Vars.world.tile(11,14);
        tile.setBlock(mindustry.content.Blocks.coreShard,Team.sharded,0);
        var core=tile.build;
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        var t=Vars.content.bullet(12);
        var b=t.create(null,Team.crux,192.21649f,133.08246f,191.55272f,-1,1,1,null);
        var c=t.create(null,Team.crux,183.78351f,90.91754f,145.82735f,-1,1,1,null);
        Mathf.rand.setSeed(1111);
        int failed=0;
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("bullet-reign.bin")))){
            for(int tick=1;tick<=38;tick++){
                Groups.bullet.updatePhysics();
                Groups.bullet.update();
                Groups.bullet.collide();
                Time.update();
                float health=in.readFloat(),wall=in.readFloat();
                int count=in.readInt(),children=in.readInt();
                int fragments=(b.frags+c.frags)*3;
                if(Math.abs(health-alpha.health)>0.001f || Math.abs(wall-core.health)>0.001f
                        || count!=Groups.bullet.size() || children!=fragments) {
                    if(++failed<=14) System.err.println("tick="+tick+" hp="+health+"/"+alpha.health+
                        " core="+wall+"/"+core.health+" count="+count+"/"+Groups.bullet.size()+" frags="+children+"/"+fragments);
                }
            }
            if(in.read()!=-1||failed>0) throw new AssertionError("Reign differences="+failed);
        }
        System.out.println("Reign contacts and fragments ticks=38");
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        var unit=UnitTypes.dagger.create(Team.crux);
        unit.set(120,128);
        unit.add();
        unit.health=1000;
        unit.updateLastPosition();
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        Mathf.rand.setSeed(1111);
        Time.time=0;
        Time.setInternalTime(0);
        int failed=0;
        try(var in=new DataInputStream(Files.newInputStream(Path.of(args[0],"bullet-scepter.bin")))){
            for(int tick=1;tick<=37;tick++){
                if(tick==1||tick==5||tick==9) {
                    Vars.content.bullet(10).create(null,Team.sharded,220,128,180,-1,1,1,null,null,120,128);
                }
                Groups.bullet.updatePhysics();
                Groups.bullet.update();
                Groups.bullet.collide();
                Time.update();
                float hp=in.readFloat();
                if(hp!=unit.health && ++failed<16) System.err.println("tick="+tick+" health="+hp+"/"+unit.health);
                for(int id:new int[]{10,11,1}){
                    int count=0;
                    for(var b:Groups.bullet) if(b.type.id==id) ++count;
                    int ox=in.readInt();
                    if(count!=ox && ++failed<16) System.err.println("tick="+tick+" bullet="+id+" count="+ox+"/"+count);
                }
            }
            if(in.read()!=-1||failed>0) throw new AssertionError("Burst differences="+failed);
        }
        reign(Path.of(args[0]));
        System.out.println("OK Scepter flight and contacts build="+Version.buildString()+" ticks=37");
    }
}
