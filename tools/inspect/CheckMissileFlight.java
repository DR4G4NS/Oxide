import arc.Core;
import arc.util.io.Writes;
import mindustry.net.Net;
import java.util.Arrays;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.*;
import mindustry.gen.*;

/** Create each carrier with the official BulletType, keep the original
 * MissileAI and run the entity through its last TimedKill update. */
public final class CheckMissileFlight {
    static int routes, frames, errors, syncs, notices;
    static final class Launch extends Net {
        final java.util.ArrayList<byte[]> packets=new java.util.ArrayList<>();
        Launch(){super(null);}
        public boolean active(){return true;}
        public boolean client(){return false;}
        public boolean server(){return true;}
        public void send(Object packet,boolean reliable){
            if(!(packet instanceof UnitSpawnCallPacket spawn) || reliable)
                throw new AssertionError("unexpected launch packet "+packet);
            var bytes=new ByteArrayOutputStream();
            bytes.write(Net.getPacketId(spawn));
            spawn.write(new Writes(new DataOutputStream(bytes)));
            packets.add(bytes.toByteArray());
            notices++;
        }
    }
    static void same(int kind,int step,byte[] rust,byte[] jar) {
        int offset=Arrays.mismatch(rust,jar);
        if(offset!=-1){
            if(++errors<=8)System.err.println("missile="+kind+" step="+step+" offset="+offset+
                " Rust="+java.util.HexFormat.of().formatHex(rust)+" JAR="+java.util.HexFormat.of().formatHex(jar));
        }
    }
    static void sync(DataInputStream in,Unit m,int step)throws IOException{
        var bytes=new ByteArrayOutputStream();
        var out=new DataOutputStream(bytes);
        out.writeInt(m.id);
        out.writeByte(m.classId());
        m.beforeWrite();
        m.writeSync(new Writes(out));
        same(m.type.id,step,in.readNBytes(in.readUnsignedShort()),bytes.toByteArray());
        syncs++;
    }

    static String error;

    static void compare(String field, float rust, float actual) {
        if(!(Math.abs(rust - actual) <= 0.0005f) && error == null)
            error = field + " Oxide=" + rust + " JAR=" + actual;
    }

    static void run(DataInputStream in) throws Exception {
        int bullet = in.readShort(), kind = in.readShort(), id = in.readInt();
        float angle = in.readFloat();
        int scenario = in.readUnsignedByte();
        Vars.state = new GameState();
        Time.clear();
        Time.setInternalTime(240);
        Time.time = 240;
        Unit owner = Vars.content.unit(45).create(Team.crux);
        owner.set(500,500);
        // Assign the same wobble phase before the missile enters the
        // indexed group. UnitDeath resolves the body by the registered ID.
        var next = mindustry.entities.EntityGroup.class.getDeclaredField("lastId");
        next.setAccessible(true);
        next.setInt(null, id);
        var server=new Launch();
        var old=Vars.net;
        try{
            Vars.net=server;
            Vars.content.bullet(bullet).create(scenario == 0 ? null : owner, Team.crux, 512,512,angle);
        }finally{
            Vars.net=old;
        }
        int expected=in.readUnsignedByte();
        if(server.packets.size()!=1)throw new AssertionError("launch calls="+server.packets.size());
        if(expected!=server.packets.size()){
            if(errors++<8)System.err.println("missile="+kind+" notices Rust="+expected+" JAR="+server.packets.size());
        }
        for(int n=0;n<expected;n++)same(kind,-1,in.readNBytes(in.readUnsignedShort()),server.packets.get(n));
        if(Groups.unit.size() != 1) throw new AssertionError("launcher " + bullet);
        Unit m = Groups.unit.index(0);
        if(m.type.id != kind) throw new AssertionError("missile " + kind);
        if(m.id != id) throw new AssertionError("missile id " + m.id + " expected " + id);
        sync(in,m,0);
        m.updateLastPosition();
        int step = 0;
        boolean reported = false;
        error = null;
        while(true) {
            step++;
            frames++;
            Time.delta = in.readFloat();
            owner.aimX = in.readFloat();
            owner.aimY = in.readFloat();
            if(scenario == 2 && step == 32) owner.dead = true;
            Time.update();
            Groups.unit.updatePhysics();
            m.update();
            boolean present = in.readBoolean();
            if(present != !m.dead)
                throw new AssertionError(kind + " mode=" + scenario + " step=" + step + " dead=" + m.dead);
            if(!present) break;
            compare("x", in.readFloat(), m.x);
            compare("y", in.readFloat(), m.y);
            compare("vx", in.readFloat(), m.vel.x);
            compare("vy", in.readFloat(), m.vel.y);
            compare("angle", in.readFloat(), m.rotation);
            compare("age", in.readFloat(), ((TimedKillc)m).time());
            if(step==1||step==2||step==11||step==31||step==33||step==77||step==151)sync(in,m,step);
            if(error != null && !reported) {
                errors++;
                reported = true;
                System.err.println(kind + " mode=" + scenario + " step=" + step + " " + error);
            }
        }
        routes++;
        Groups.clear();
    }

    static int impacts;
    static void contacts(Path folder) throws Exception {
        var input = folder.resolve("missile-impacts-" + Version.buildString() + ".bin");
        var next = mindustry.entities.EntityGroup.class.getDeclaredField("lastId");
        next.setAccessible(true);
        var lightning = mindustry.entities.Lightning.class.getDeclaredField("lastSeed");
        lightning.setAccessible(true);
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(input)))) {
            for (int index = 0; index < 70; index++) {
                int bullet = in.readShort(), kind = in.readShort(), id = in.readInt();
                int mode = in.readUnsignedByte(), block = in.readShort();
                Groups.clear();
                Vars.state = new GameState();
                Vars.indexer = new BlockIndexer();
                var owner = Vars.content.unit(45).create(Team.sharded);
                owner.set(64, 64);
                var victim = Vars.content.unit(mode == 4 ? 15 : 0).create(Team.crux);
                victim.set(155, 128);
                victim.add();
                victim.health = 100000;
                victim.shield = 9;
                var tile = Vars.world.tile(17, 16);
                if (block != 0) {
                    tile.setBlock(Vars.content.block(block), Team.crux, 0);
                    tile.build.health = 50000;
                    Vars.indexer.addIndex(tile);
                }
                Time.clear();
                Time.setInternalTime(240);
                Time.time = 240;
                Time.delta = 1;
                arc.math.Mathf.rand.setSeed(1111);
                lightning.setInt(null, 0);
                next.setInt(null, id);
                Vars.content.bullet(bullet).create(owner, Team.sharded, 128, 128, 0);
                Unit missile = Groups.unit.getByID(id);
                if (missile.type.id != kind) throw new AssertionError("carrier " + kind);
                missile.updateLastPosition();
                boolean failed = false;
                for (int tick = 1; tick <= 72; tick++) {
                    Time.update();
                    victim.x = in.readFloat();
                    victim.updateLastPosition();
                    victim.vel.setZero();
                    victim.deltaX = victim.deltaY = 0;
                    owner.aimX = in.readFloat();
                    owner.aimY = 128;
                    Vars.state.teams.updateTeamStats();
                    Groups.unit.updatePhysics();
                    if (!missile.dead) missile.update();
                    Groups.bullet.updatePhysics();
                    Groups.bullet.update();
                    Groups.bullet.collide();
                    boolean live = in.readBoolean();
                    float health = in.readFloat(), shield = in.readFloat();
                    int children = in.readUnsignedShort(), bullets = in.readUnsignedShort();
                    int splits = Groups.unit.count(u -> u != missile && u.isMissile() && !u.dead);
                    if (!failed && (live == missile.dead || Math.abs(health - victim.health) > 0.0001f
                            || shield != victim.shield || children != splits || bullets != Groups.bullet.size())) {
                        failed = true;
                        errors++;
                        System.err.println("missile=" + kind + " mode=" + mode + " step=" + tick
                            + " alive=" + live + "/" + !missile.dead + " health=" + health + "/" + victim.health
                            + " shield=" + shield + "/" + victim.shield + " splits=" + children + "/" + splits
                            + " bullets=" + bullets + "/" + Groups.bullet.size());
                    }
                    if (!live) {
                        impacts++;
                        break;
                    }
                }
                if (block != 0) tile.setAir();
            }
            replacements(in, next);
            if (in.read() != -1) throw new AssertionError("trailing contacts");
        }
    }

    // A temporary disarm isolates the two target searches from contact
    // damage. The old and new belts occupy exactly the same tile.
    static void replacements(DataInputStream in, java.lang.reflect.Field next) throws Exception {
        var lock = mindustry.entities.units.AIController.class.getDeclaredField("target");
        lock.setAccessible(true);
        int acquired = 0, retained = 0;
        for (int i=0; i<14; i++) {
            int bullet=in.readShort(), id=in.readInt();
            boolean replace=in.readBoolean();
            Groups.clear();
            Vars.state = new GameState();
            Vars.indexer = new BlockIndexer();
            var tile=Vars.world.tile(17,16);
            tile.setBlock(Vars.content.block(257),Team.crux,0);
            Vars.indexer.addIndex(tile);
            var original=tile.build;
            var owner=Vars.content.unit(45).create(Team.sharded);
            owner.set(64,64);
            Time.clear();
            Time.setInternalTime(240);
            Time.time=240;
            Time.delta=1;
            next.setInt(null,id);
            Vars.content.bullet(bullet).create(owner,Team.sharded,128,128,0);
            Unit missile=Groups.unit.getByID(id);
            missile.vel.setZero();
            missile.apply(mindustry.content.StatusEffects.disarmed,8f);
            missile.updateLastPosition();
            for(int tick=1;tick<=2;tick++){
                if (tick==2 && replace) {
                    tile.setAir();
                    tile.setBlock(Vars.content.block(257), Team.crux,0);
                    Vars.indexer.addIndex(tile);
                    if (tile.build==original) throw new AssertionError("replacement kept its identity");
                }
                Time.update();
                owner.aimX=tick==1?136:240;
                owner.aimY=128;
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                missile.update();
                boolean selected=in.readBoolean();
                Object actual=lock.get(missile.controller());
                if(missile.dead || actual != (selected ? original : null))
                    throw new AssertionError("carrier="+bullet+" tick="+tick+" replace="+replace+" selected="+selected+" actual="+actual+" dead="+missile.dead);
                compare("carrier x",in.readFloat(),missile.x);
                compare("carrier y",in.readFloat(),missile.y);
                if(tick==1 && selected) acquired++;
                if(tick==2 && selected) retained++;
            }
            tile.setAir();
        }
        if(error!=null) throw new AssertionError(error);
        if(acquired!=14 || retained!=7) throw new AssertionError("belt locks "+acquired+"/"+retained);
        System.out.println("Missile identity acquired="+acquired+" retained="+retained+" replaced=7");
    }

    static int locks;
    static void acquisition(Path folder) throws Exception {
        var differences = new java.util.TreeMap<String, Integer>();
        int acquired = 0;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(folder.resolve("missile-locks.bin"))))) {
            for (int index = 0; index < 504; index++) {
                int kind = in.readShort(), block = in.readShort(), scenario = in.readUnsignedByte();
                Vars.state = new GameState();
                Vars.indexer = new BlockIndexer();
                var rules = Vars.state.rules;
                rules.coreCapture = scenario == 4;
                rules.fog = scenario == 5 || scenario == 6;
                rules.staticFog = scenario != 6;
                rules.limitMapArea = scenario == 7;
                rules.limitX = 21;
                rules.limitY = 20;
                rules.limitWidth = rules.limitHeight = 16;
                var owner = Vars.content.unit(45).create(Team.sharded);
                owner.aimX = owner.aimY = scenario == 1 ? 128 : 32;
                var missile = Vars.content.unit(kind).create(Team.sharded);
                var ai = (mindustry.ai.types.MissileAI)missile.controller();
                ai.shooter = owner;
                var tile = Vars.world.tile(16, 16);
                var enemy = Team.get(scenario == 2 ? 1 : scenario == 3 || scenario == 4 ? 0 : 2);
                tile.setBlock(Vars.content.block(block), enemy, 0);
                Vars.indexer.addIndex(tile);
                for (int n = 0; n < 12; n++) {
                    missile.set(in.readFloat(), in.readFloat());
                    var target = ai.target(missile.x, missile.y, missile.range(),
                        missile.type.targetAir, missile.type.targetGround);
                    boolean found = target == tile.build;
                    if (found) acquired++;
                    if (found != in.readBoolean()) {
                        String key = tile.block().name + " scenario=" + scenario + " jar=" + found;
                        differences.merge(key, 1, Integer::sum);
                    }
                    locks++;
                }
                tile.setAir();
            }
            if (in.read() != -1) throw new AssertionError("trailing locks");
        }
        if (!differences.isEmpty()) throw new AssertionError("acquired=" + acquired + " " + differences);
        System.out.println("Missile targets acquired=" + acquired);
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckPathfinder.init(128,128);
        Vars.collisions = new EntityCollisions();
        Vars.fogControl = new FogControl();
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        Vars.spawner = new WaveSpawner();
        Core.audio = new arc.mock.MockAudio();
        Core.camera = new arc.graphics.Camera();
        Core.graphics = new arc.mock.MockGraphics();
        Groups.resize(-250,-250,1600,1600);
        var input = Files.newInputStream(Path.of(args[0], "missiles.bin"));
        try(var in = new DataInputStream(new BufferedInputStream(input))) {
            while(in.available() > 0) run(in);
        }
        if(notices != 28 || syncs != 204 || errors != 0) throw new AssertionError(errors+" differing calls or sync records in "+routes+" launches, "+syncs+" syncs");
        System.out.println("OK missile sync notices="+notices+" records="+syncs);
        acquisition(Path.of(args[0]));
        contacts(Path.of(args[0]));
        CheckMissileOwner.run(args[0]);
        CheckMissileTurns.run(args[0]);
        CheckMissileClocks.run(args[0]);
        CheckMissileScans.run(args[0]);
        CheckMissileCargo.run(args[0]);
        if(errors != 0) throw new AssertionError(errors + " missile routes diverged");
        System.out.println("OK missile flights build=" + Version.buildString() + " routes=" + routes + " frames=" + frames + " locks=" + locks + " impacts=" + impacts);
    }
}
