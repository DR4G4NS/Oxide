import arc.Core;
import arc.mock.MockApplication;
import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.entities.Units;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.net.Packet;
import mindustry.world.Tile;

/** Watch calls made by the native reader, and drain the application's
 * posted work only after the last add or the end of the unit update. */
public final class CheckUnitLimits {
    static final ArrayDeque<Runnable> pending = new ArrayDeque<>();
    static final ByteArrayOutputStream calls = new ByteArrayOutputStream();
    static String context;
    static int cap, env, bodies, remaining, cases, destroys, pilots;

    static void check(String key, int rust, int jar) {
        if (rust != jar) throw new AssertionError(context+" "+key+" Rust="+rust+" JAR="+jar);
    }

    static void start() {
        calls.reset();
        pending.clear();
        Time.clear();
        Time.delta = 1f;
    }

    static int compare(DataInputStream in, boolean loading) throws Exception {
        int before = Groups.unit.size();
        int count = 0;
        while (!pending.isEmpty()) {
            if (++count > 5000) throw new AssertionError("posted work did not settle");
            pending.remove().run();
        }
        byte[] rust = in.readNBytes(in.readInt()), jar = calls.toByteArray();
        int pos = Arrays.mismatch(rust,jar);
        if (pos != -1) {
            var hex = HexFormat.of();
            int offset = Math.max(0,pos-6);
            throw new AssertionError(context+" RPC byte "+pos+" Rust="+rust.length+" "+hex.formatHex(rust,offset,Math.min(rust.length,pos+18))
                +" JAR="+jar.length+" "+hex.formatHex(jar,offset,Math.min(jar.length,pos+18)));
        }
        if (loading) check("destroyed",rust.length/11,before-Groups.unit.size());
        check("stats",in.readInt(),Vars.state.stats.enemyUnitsDestroyed);
        return before;
    }

    static void capChecks(Path dir, DataInputStream in) throws Exception {
        for (int scenario=0; scenario<12; scenario++) {
            context = "save="+scenario;
            start();
            CheckWorldSave.load(dir.resolve("cap-"+scenario+".msav"));
            for (int team : new int[]{1,2,5,6,255}) {
                check("team "+team,in.readInt(),Units.getCap(Team.get(team)));
            }
            bodies += compare(in,true);
            check("survivors",in.readUnsignedShort(),Groups.unit.size());
            for (var u : Groups.unit.copy()) {
                check("order",in.readInt(),u.id);
                if (u.dead || !u.isAdded()) throw new AssertionError(context+" invalid unit "+u);
                remaining++;
            }
        }
        if (in.read() != -1) throw new AssertionError("extra save data");
    }

    static void environment(DataInputStream in) throws Exception {
        while (in.available() > 0) {
            Groups.clear();
            Vars.state = new GameState();
            Vars.indexer = new BlockIndexer();
            start();
            int kind = in.readShort();
            boolean pilot = in.readBoolean(), moving = in.readBoolean();
            int flags = in.readInt(), id = in.readInt();
            context = "kind="+kind+" env="+flags+" pilot="+pilot+" moving="+moving;
            Vars.state.rules.env = flags;
            Vars.state.rules.unitCap = 100;
            Vars.world.resize(40,40);
            var type = Vars.content.unit(kind);
            for (int y=0; y<40; y++) for (int x=0; x<40; x++)
                Vars.world.tiles.set(x,y,new Tile(x,y,type.naval ? 21 : 33,0,0));
            Unit u = type.create(Team.sharded);
            u.spawnedByCore = pilot;
            u.set(moving ? 128f : 160f,160f);
            u.id = id;
            u.add();
            if (pilot) {
                var owner = Player.create();
                owner.team(u.team);
                owner.unit(u);
                owner.add();
                pilots++;
            } else u.controller(new AIController(){ public void updateUnit(){} });
            // Groups.update samples displacement before a Unit.update.
            u.set(160f,160f);
            Groups.unit.updatePhysics();
            arc.math.Mathf.rand.setSeed(471);
            u.update();
            compare(in,false);
            check("death shots",in.readShort(),Groups.bullet.size());
            check("units",in.readShort(),Groups.unit.size());
            int puddles = 0;
            for (Tile tile : Vars.world.tiles) if (mindustry.entities.Puddles.get(tile) != null) puddles++;
            check("puddles",in.readShort(),puddles);
            if (!u.isAdded()) CheckTerrain.equal(context+" next random",in.readFloat(),arc.math.Mathf.rand.nextFloat());
            if (u.isAdded() != type.supportsEnv(flags)) throw new AssertionError(context+" live="+u.isAdded());
            cases++;
        }
    }

    public static void main(String[] args) throws Exception {
        var dir = Path.of(args[0]);
        Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods = new mindustry.mod.Mods();
        Vars.collisions = new mindustry.entities.EntityCollisions();
        Core.app = new MockApplication() {
            public void post(Runnable r) {pending.add(r);}
        };
        Vars.net = new Net(null) {
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public void send(Object obj,boolean reliable) {
                if (obj instanceof UnitCapDeathCallPacket) cap++;
                else if (obj instanceof UnitEnvDeathCallPacket) env++;
                else if (obj instanceof UnitDestroyCallPacket) destroys++;
                else if (obj instanceof UnitDeathCallPacket || obj instanceof UnitDespawnCallPacket)
                    throw new AssertionError(context+" wrong cause "+obj.getClass().getSimpleName());
                else return;
                if (!reliable) throw new AssertionError(context+" unreliable notification");
                Packet packet = (Packet)obj;
                calls.write(Net.getPacketId(packet));
                packet.write(new Writes(new DataOutputStream(calls)));
            }
        };
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("caps.bin"))))) {
            capChecks(dir,in);
        }
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("environment.bin"))))) {
            environment(in);
        }
        System.out.println("OK unit limits build="+Version.buildString()+" saves=12 bodies="+bodies+" remaining="+remaining+
            " over="+cap+" cases="+cases+" pilots="+pilots+" incompatible="+env+" destroyed="+destroys);
    }
}
