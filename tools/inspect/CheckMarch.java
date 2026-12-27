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
    static final Set<String> failures=new LinkedHashSet<>();
    static void same(String key,float rust,float jar){
        if(Float.floatToIntBits(rust)==Float.floatToIntBits(jar))return;
        if(failures.add(layout+" "+key) && failures.size()<=80)
            System.err.println("layout="+layout+" tick="+tick+" "+key+" Rust="+rust+" JAR="+jar);
    }
    static void run(DataInputStream in)throws Exception{
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=false;
        Vars.indexer=new BlockIndexer();
        Vars.controlPath=new ControlPathfinder();
        for(int y=0;y<112;y++)for(int x=0;x<112;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var guns=new TurretBuild[3];
        for(int i=0;i<guns.length;i++){
            var cell=Vars.world.tile(in.readInt());
            cell.setBlock(Blocks.duo,Team.crux,0);
            guns[i]=(TurretBuild)cell.build;
            guns[i].placed();
            Blocks.duo.placeEnded(cell,null,0,null);
            guns[i].health=320;
            Vars.indexer.addIndex(cell);
        }
        var units=new Unit[12];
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
            var ai=unit.command();
            ai.command(UnitCommand.moveCommand);
            ai.setStance(UnitStance.holdFire);
            ai.commandPosition(new Vec2(785,unit.y));
            units[i]=unit;
        }
        CheckPathfinder.pack();
        Time.time=1000;
        Time.setInternalTime(1000);
        Mathf.rand.setSeed(1123);
        for(tick=1;tick<=720;tick++){
            arc.Events.fire(mindustry.game.EventType.Trigger.update);
            Vars.state.updateId++;
            Time.delta=1;
            Time.update();
            Vars.state.teams.updateTeamStats();
            Groups.bullet.updatePhysics();
            Groups.unit.updatePhysics();
            float[][] prev=new float[units.length][];
            for(int i=0;i<units.length;i++){
                var u=units[i];
                prev[i]=new float[]{u.health,u.shield,u.x};
            }
            Groups.unit.update();
            CheckPathfinder.work();
            for(var gun:guns)
                while(gun.acceptItem(gun,Items.copper))gun.handleItem(gun,Items.copper);
            Groups.build.update();
            Groups.bullet.update();
            Groups.bullet.collide();
            for(int i=0;i<units.length;i++){
                Unit u=units[i];
                String k=i+" "+u.type.name+" ";
                same(k+"x",in.readFloat(),u.x);
                same(k+"y",in.readFloat(),u.y);
                same(k+"vx",in.readFloat(),u.vel.x);
                same(k+"vy",in.readFloat(),u.vel.y);
                same(k+"rotation",in.readFloat(),u.rotation);
                same(k+"health",in.readFloat(),u.health);
                same(k+"shield",in.readFloat(),u.shield);
                bodies++;
                if(u.health>prev[i][0])healed++;
                if(u.shield>prev[i][1])shielded++;
                if(u.health<prev[i][0]||u.shield<prev[i][1])hurt++;
                if(u.x!=prev[i][2])moving++;
            }
            for(int i=0;i<guns.length;i++){
                var t=guns[i];
                String k="gun"+i+" ";
                same(k+"target",in.readInt(),t.target instanceof Unit u?u.id:-1);
                same(k+"ax",in.readFloat(),t.targetPos.x);
                same(k+"ay",in.readFloat(),t.targetPos.y);
                same(k+"rotation",in.readFloat(),t.rotation);
                same(k+"reload",in.readFloat(),t.reloadCounter);
                same(k+"shots",in.readInt(),t.totalShots);
                if(tick==720)shots+=t.totalShots;
                if(tick%90==0){
                    var raw=new ByteArrayOutputStream();
                    t.writeSync(Writes.get(new DataOutputStream(raw)));
                    same(k+"body",-1,Arrays.mismatch(in.readNBytes(in.readInt()),raw.toByteArray()));
                    records++;
                }
            }
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckPathfinder.init(112,112);
        Vars.collisions=new EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.camera=new arc.graphics.Camera();
        Core.graphics=new arc.mock.MockGraphics();
        Groups.resize(-250,-250,1400,1400);
        var file=Path.of(args[0],"march-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
            for(layout=0;layout<4;layout++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing groups");
        }
        if(!failures.isEmpty())throw new AssertionError(failures.size()+" divergent properties");
        System.out.println("OK march build="+Version.buildString()+" bodies="+bodies+" healed="+healed
            +" shielded="+shielded+" hurt="+hurt+" moving="+moving+" shots="+shots+" snapshots="+records);
    }
}
