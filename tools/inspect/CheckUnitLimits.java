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
            check("before posted removals",in.readInt(),Groups.unit.size());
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
        // BlockIndexer registers persistent tile listeners. The arenas
        // contain only empty ground or water, so keep one empty index
        // across cases. Each case still recreates every tile and body.
        Vars.indexer = new BlockIndexer();
        while (in.available() > 0) {
            Groups.clear();
            Vars.state = new GameState();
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

    static int legacy;
    static void oldFrames(Path dir,DataInputStream in) throws Exception {
        for(String label:new String[]{"v4","v5","v6","v7","v8","v9","v10","v11","v5-archipelago-poly"}){
            context = "legacy "+label;
            start();
            CheckWorldSave.load(dir.resolve("legacy-"+label+".msav"));
            check("readable",1,Groups.unit.size());
            Unit u = Groups.unit.first();
            check("class",in.readUnsignedByte(),u.classId());
            check("kind",in.readShort(),u.type.id);
            check("team",in.readUnsignedByte(),u.team.id);
            CheckTerrain.equal(context+" health",in.readFloat(),u.health);
            if(in.readBoolean()!=u.spawnedByCore || in.readBoolean()!=u.dead)
                throw new AssertionError(context+" origin or death flag");
            check("posted",u.dead?1:0,pending.size());
            // These synthetic framing examples have a null stack item.
            // Compare the load boundary only. Complete typed saves above
            // exercise the posted callbacks through removal and statistics.
            legacy++;
        }
        if(in.read()!=-1) throw new AssertionError("extra legacy data");
    }

    static int decisions, held;
    static void teamCount(DataInputStream in,int teamId,int kind) throws Exception {
        var team = Team.get(teamId);
        var type = Vars.content.unit(kind);
        int value = in.readInt();
        check("team "+teamId+" kind "+kind+" count",value,team.data().countType(type));
        if (in.readBoolean() != Units.canCreate(team,type))
            throw new AssertionError(context+" creation team "+teamId+" kind "+kind);
        var old = Vars.state.rules.defaultTeam;
        Vars.state.rules.defaultTeam = team;
        var goal = new mindustry.game.MapObjectives.UnitCountObjective(type,value);
        if (!goal.update()) throw new AssertionError(context+" objective not ready "+type);
        goal.count++;
        if (goal.update()) throw new AssertionError(context+" premature objective "+type);
        Vars.state.rules.defaultTeam = old;
        decisions++;
    }

    static void crew(Path dir,DataInputStream in) throws Exception {
        start();
        CheckWorldSave.load(dir.resolve("crew.msav"));
        var oct = Groups.unit.getByID(in.readInt());
        var rules = Vars.state.rules;
        Vars.state.teams.updateTeamStats();
        check("ships",13,Groups.unit.size());
        for (int sample=0; sample<8; sample++) {
            context = "rules="+sample;
            rules.unitCap = sample % 4;
            rules.pvp = sample>=4;
            rules.unitWhitelist = sample==3 || sample==7;
            rules.bannedUnits.clear();
            if (sample%2==1) for(int kind : new int[]{0,15,37,59,63}) rules.bannedUnits.add(Vars.content.unit(kind));
            for (int team : new int[]{1,2,5,6})
                for (int kind=0; kind<70; kind++) teamCount(in,team,kind);
        }
        rules.defaultTeam = Team.get(5);
        rules.waveTeam = Team.sharded;
        rules.unitCap = 1;
        rules.unitWhitelist = false;
        rules.bannedUnits.clear();
        oct.killed();
        for (int tick=0;tick<=80;tick++) {
            context = "fall="+tick;
            if (tick!=0 && oct.isAdded()) oct.update();
            Vars.state.teams.updateTeamStats();
            check("hostiles",in.readInt(),Groups.unit.count(u->u.team==rules.waveTeam && u.isEnemy()));
            check("destroyed",in.readInt(),Vars.state.stats.enemyUnitsDestroyed);
            for (int kind : new int[]{24,22,15}) teamCount(in,1,kind);
            if (oct.isAdded()) held++;
        }
        if (in.read()!=-1) throw new AssertionError("extra team data");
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
        int before = destroys;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("crew.bin"))))) {
            crew(dir,in);
        }
        check("landings",1,destroys-before);
        int beforeLegacy = cap;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("legacy.bin"))))) {
            oldFrames(dir,in);
        }
        check("legacy rejections",8,cap-beforeLegacy);
        System.out.println("OK unit limits build="+Version.buildString()+" saves=12 bodies="+bodies+" remaining="+remaining+
            " over="+beforeLegacy+" cases="+cases+" pilots="+pilots+" incompatible="+env+" destroyed="+before+
            " requests="+decisions+" held="+held+" legacy="+legacy);
    }
}
