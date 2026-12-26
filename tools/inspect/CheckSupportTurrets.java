import arc.math.Mathf;
import arc.math.Rand;
import arc.util.Time;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.defense.turrets.BaseTurret.BaseTurretBuild;
import mindustry.world.blocks.defense.turrets.TractorBeamTurret.TractorBeamBuild;
import mindustry.world.blocks.defense.turrets.PointDefenseTurret.PointDefenseBuild;

/** Compare locks, impulses, damage, reloads and the bytes written by both support turrets. */
public final class CheckSupportTurrets {
    static int tick, block, snapshots;
    static final Map<String,Integer> errors = new LinkedHashMap<>();
    static DataInputStream in;

    static void mismatch(String field,Object rust,Object jar) {
        if (errors.merge(field,1,Integer::sum)<=3)
            System.err.println(block+" tick="+tick+" "+field+" Oxide="+rust+" JAR="+jar);
    }
    static void compare(String field,float value) throws IOException {
        float rust=in.readFloat();
        if (rust!=value) mismatch(field,rust,value);
    }

    static void snapshot(BaseTurretBuild t) throws IOException {
        byte[] expected=in.readNBytes(in.readInt());
        var bytes=new ByteArrayOutputStream();
        t.writeSync(Writes.get(new DataOutputStream(bytes)));
        if (!Arrays.equals(expected,bytes.toByteArray())) {
            var hex=HexFormat.of();
            mismatch("sync",hex.formatHex(expected),hex.formatHex(bytes.toByteArray()));
        }
        var copy=(BaseTurretBuild)t.block.newBuilding().create(t.block,t.team);
        var body=new DataInputStream(new ByteArrayInputStream(expected));
        copy.readAll(Reads.get(body),t.version());
        if (body.available()!=0 || copy.rotation!=t.rotation) mismatch("save",t.rotation,copy.rotation);
        snapshots++;
    }

    static void run() throws Exception {
        block=in.readShort();
        var tile=Vars.world.tile(48,48);
        tile.setBlock(Vars.content.block(block),Team.sharded,0);
        var t=(BaseTurretBuild)tile.build;
        t.placed();
        t.health=320;
        Vars.state.rules.blockDamageMultiplier=0.75f;
        Vars.state.rules.teams.get(Team.sharded).blockDamageMultiplier=1.5f;
        Vars.state.rules.unitHealthMultiplier=1.25f;
        var units=new ArrayList<Unit>();
        for (int id : new int[]{0,15,15,18,17}) {
            var u=Vars.content.unit(id).create(units.size()==1 ? Team.sharded : Team.crux);
            u.set(t.x,t.y);
            u.id=41+units.size();
            u.add();
            u.health=750;
            u.shield=6.25f;
            units.add(u);
        }
        var bullets=new ArrayList<Bullet>();
        for (int damage : new int[]{400,400,13,133,48,480,400}) {
            int index=bullets.size();
            var b=Vars.content.bullet(index==1 ? 7 : 6).create(null,index==0 ? Team.sharded : Team.crux,t.x,t.y,0);
            b.damage=damage;
            bullets.add(b);
        }
        Time.clear();
        Time.time=240;
        Time.setInternalTime(240);
        Mathf.rand.setSeed(1111);
        for (tick=1;tick<=720;tick++) {
            Time.update();
            t.power.status=in.readFloat();
            float scale=in.readFloat();
            if (scale>1) t.applyBoost(scale,1.5f);
            t.enabled=in.readBoolean();
            boolean consuming=in.readBoolean();
            if (t.shouldConsume()!=consuming) mismatch("consuming",consuming,t.shouldConsume());
            for (var u : units) u.set(in.readFloat(),in.readFloat());
            for (var b : bullets) {
                float x=in.readFloat(), y=in.readFloat();
                if (b.isAdded()) b.set(x,y);
            }
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            Groups.bullet.updatePhysics();
            t.update();
            int lock=in.readInt();
            int actual=t instanceof TractorBeamBuild a ? units.indexOf(a.target)
                : bullets.indexOf(((PointDefenseBuild)t).target);
            if (lock!=actual) mismatch("target",lock,actual);
            compare("angle",t.rotation);
            compare("reload",t instanceof PointDefenseBuild b ? b.reloadCounter : 0);
            compare("efficiency",t.efficiency);
            compare("potential",t.potentialEfficiency);
            for (var u : units) {
                compare("health",u.health);
                compare("shield",u.shield);
                compare("vx",u.vel.x);
                compare("vy",u.vel.y);
            }
            for (var b : bullets) compare("bullet",b.isAdded()?b.damage:-1);
            if (in.readLong()!=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong()) mismatch("random",1,0);
            if (tick==1 || tick%90==0) snapshot(t);
        }
        Groups.isClearing=true;
        Groups.bullet.clear();
        Groups.unit.clear();
        Groups.isClearing=false;
        tile.setAir();
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Vars.world.resize(128,128).fill();
        try (var data=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"support-turrets.bin"))))) {
            in=data;
            run();
            run();
            if (data.read()!=-1) throw new AssertionError("trailing support data");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK support turrets build="+Version.buildString()+" ticks=1440 snapshots="+snapshots);
    }
}
