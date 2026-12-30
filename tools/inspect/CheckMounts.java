import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.content.Bullets;
import arc.util.io.Writes;
import mindustry.type.weapons.*;

/** Exercise actual initialized Weapon.update and Time.run across a change of orders. */
public final class CheckMounts {
    static int kind,tick,failed;
    static DataInputStream in;
    static final Set<String> seen=new TreeSet<>();
    static void same(String key,float expected,float actual,float tolerance){
        if(Float.isFinite(expected) && Float.isFinite(actual) && Math.abs(expected-actual)<=tolerance) return;
        ++failed;
        if(seen.add(kind+"/"+key) && seen.size()<80)
            System.err.println("kind="+kind+" tick="+tick+" "+key+" Rust="+expected+" JAR="+actual);
    }
    static void check(String key,float value) throws IOException {same(key,in.readFloat(),value,0.0005f);}
    static boolean controlled(mindustry.type.Weapon w) {
        return w.controllable && !w.shootOnDeath && !(w instanceof RepairBeamWeapon) && !(w instanceof PointDefenseWeapon);
    }
    static void reset(){
        Groups.isClearing=true;
        Groups.unit.clear();
        Groups.bullet.clear();
        Groups.isClearing=false;
        Time.clear();
        Time.time=240;
        Time.setInternalTime(240);
    }
    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        var calls = new ByteArrayOutputStream();
        Vars.net = new Net(null) {
            @Override public boolean active() {return true;}
            @Override public boolean server() {return true;}
            @Override public boolean client() {return false;}
            @Override public void send(Object object, boolean reliable) {
                if (object instanceof CreateBulletCallPacket packet) {
                    if (reliable) throw new AssertionError("unexpected TCP creation");
                    calls.write(Net.getPacketId(packet));
                    packet.write(new Writes(new DataOutputStream(calls)));
                }
            }
        };
        int cases=0,mounts=0,rounds=0,missiles=0;
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"bullet-mounts-"+Version.buildString()+".bin"))))){
            in=stream;
            for(var type:Vars.content.units()){
                if(!type.weapons.contains(CheckMounts::controlled)) continue;
                reset();
                kind=in.readShort();
                same("unit",kind,type.id,0);
                var u=type.create(Team.sharded);
                u.set(85,88);
                u.add();
                u.updateLastPosition();
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                Mathf.rand.setSeed(1111);
                cases++;
                int count=in.readUnsignedByte();
                same("mounts",count,type.weapons.count(CheckMounts::controlled),0);
                var indices=new ArrayList<Integer>();
                for(int i=0;i<count;i++){
                    int j=in.readUnsignedByte();
                    if(!controlled(u.mounts[j].weapon)) throw new AssertionError("Wrong mount "+kind+"/"+j);
                    indices.add(j);
                    mounts++;
                }
                for(tick=1;tick<=540;tick++){
                    Time.update();
                    u.set(in.readFloat(),in.readFloat());
                    u.rotation=in.readFloat();
                    u.vel.set(in.readFloat(),in.readFloat());
                    u.deltaX=u.vel.x;u.deltaY=u.vel.y;
                    float aimX=in.readFloat(),aimY=in.readFloat();
                    boolean shoot=in.readBoolean(),rotate=in.readBoolean();
                    // The same manual trigger also drives a controllable
                    // repair beam. TypeIO writes all mounts in index order.
                    for(var m:u.mounts){
                        if(!controlled(m.weapon) && !(m.weapon.controllable && m.weapon instanceof RepairBeamWeapon))continue;
                        m.aimX=aimX;
                        m.aimY=aimY;
                        m.rotate=rotate;
                        m.shoot=shoot;
                        m.weapon.update(u,m);
                    }
                    for(int j:indices){
                        var m=u.mounts[j];
                        check("rotation",m.rotation);
                        check("target",m.targetRotation);
                        check("warmup",m.warmup);
                        check("reload",m.reload);
                        same("side",in.readBoolean()?1:0,m.side?1:0,0);
                        same("charging",in.readBoolean()?1:0,m.charging?1:0,0);
                        same("scheduled",in.readInt(),m.totalShots,0);
                        same("barrel",in.readInt(),m.barrelCounter,0);
                    }
                    var wire=new ByteArrayOutputStream();
                    mindustry.io.TypeIO.writeMounts(new arc.util.io.Writes(new DataOutputStream(wire)),u.mounts);
                    byte[] bytes=in.readNBytes(wire.size());
                    if(!Arrays.equals(bytes,wire.toByteArray()))same("mount sync",1,0,0);
                    var bullets=new ArrayList<Bullet>();
                    for(var b:Groups.bullet)bullets.add(b);
                    int n=in.readUnsignedShort();
                    same("fired",n,bullets.size(),0);
                    rounds+=n;
                    for(int j=0;j<n;j++){
                        if(j>=bullets.size()){in.skipNBytes(34);continue;}
                        var b=bullets.get(j);
                        same("bullet",in.readShort(),b.type.id,0);
                        check("x",b.x);check("y",b.y);check("vx",b.vel.x);check("vy",b.vel.y);
                        check("life",b.lifetime);check("damage",b.damage);check("aimX",b.aimX);check("aimY",b.aimY);
                    }
                    var children=new ArrayList<Unit>();
                    for(var unit:Groups.unit) if(unit!=u)children.add(unit);
                    int launched=in.readUnsignedByte();
                    same("launches",launched,children.size(),0);
                    missiles+=launched;
                    for(int j=0;j<launched;j++){
                        if(j>=children.size()){in.skipNBytes(22);continue;}
                        var child=children.get(j);
                        same("missile",in.readShort(),child.type.id,0);
                        check("mx",child.x);check("my",child.y);check("heading",child.rotation);
                        check("speedX",child.vel.x);check("speedY",child.vel.y);
                    }
                    // Isolate creation and mount clocks from impacts and beam lifetime.
                    Groups.isClearing=true;
                    Groups.bullet.clear();
                    for(var child:children)child.remove();
                    Groups.isClearing=false;
                }
                if(in.readLong()!=Mathf.rand.nextLong())same("random",1,0,0);
            }
            if(in.read()!=-1)throw new AssertionError("Trailing mount records");
        }
        System.out.println("Units="+cases+" mounts="+mounts+" ticks="+(mounts*540)+" shots="+rounds+" missiles="+missiles);
        if(failed!=0)throw new AssertionError("Mount differences="+failed);
        if (calls.size() != 0) throw new AssertionError("ordinary weapon emitted a free network shot");
        CheckShootSpeed.compare(Path.of(args[0]));
        for (int i = 0; i < 32; i++) {
            Mathf.rand.setSeed(711 + i);
            float angle = Mathf.random(360f);
            float speed = i % 2 == 1 ? Mathf.random(0.5f, 1f) : 1f;
            Bullets.fireball.createNet(Team.derelict, 41f + i, 85f, angle, -1f, speed, 1f);
        }
        var expected = Files.readAllBytes(Path.of(args[0], "fireball-calls.bin"));
        int mismatch = Arrays.mismatch(expected, calls.toByteArray());
        if (mismatch != -1 || calls.size() != 32 * 28)
            throw new AssertionError("fireball calls differ at byte " + mismatch + " of " + calls.size());
        System.out.println("OK Weapon clocks and launches build="+Version.buildString()
            + " predicted=0 fireballs=32 bytes=" + calls.size());
    }
}
