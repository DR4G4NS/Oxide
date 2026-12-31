import arc.Core;
import arc.math.Mathf;
import arc.math.geom.Point2;
import arc.math.geom.Vec2;
import arc.struct.Seq;
import arc.util.*;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.Blocks;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.entities.units.AIController;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.type.ItemStack;
import mindustry.world.Tile;
import mindustry.world.blocks.payloads.UnitPayload;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Run WaveSpawner or LExecutor with a seeded Arc stream. Packet handling
 * runs on the same JAR as the reference world and must round trip every byte. */
public final class CheckDeployment {
    static int cases, units, errors, spills;
    static String error;
    record Start(short kind, int team, float x, float y, float angle, float scan) {}
    static final Map<Integer, List<Start>> attacks = new TreeMap<>();

    static void savedAttacks(Path dir) throws Exception {
        // CheckPathfinder.init keeps map generation open for its synthetic
        // tiles. Native loads need their own begin/end cycle for proximity,
        // core registration and marker discovery.
        Vars.world.setGenerating(false);
        Vars.customMapDirectory = new arc.files.Fi(dir.toFile());
        Vars.maps = new mindustry.maps.Maps();
        Vars.waves = new Waves();
        var timer = AIController.class.getDeclaredField("timer");
        timer.setAccessible(true);
        for (var test : attacks.entrySet()) {
            int mode = test.getKey();
            Time.setInternalTime(0);
            CheckWorldSave.load(dir.resolve("attack-" + mode + ".msav"));
            CheckCampaign.stopPathfinder();
            if (Vars.state.tick != 240.25 || Time.time != 0f)
                throw new AssertionError("MSAV attack clocks " + Vars.state.tick + "/" + Time.time);
            if (Vars.spawner.countSpawns() != 2 || Vars.state.wave != 18 || Vars.state.rules.unitCap != 5000
                || Team.sharded.cores().size != 1 || Team.crux.cores().size != 1
                || !Vars.state.rules.attackMode || Vars.state.rules.wavesSpawnAtCores != (mode != 4))
                throw new AssertionError("MSAV attack rules " + mode);
            var core = (CoreBuild)Vars.world.build(92, 83);
            if (!Objects.equals(core.commandPos, mode == 3 ? new Vec2(498.25f, 411.5f) : null))
                throw new AssertionError("lost core target " + mode);
            Mathf.rand.setSeed(4910 + mode + Vars.state.wave);
            Vars.logic.runWave();
            var expected = test.getValue();
            if (Groups.unit.size() != expected.size()) {
                var r=Vars.state.rules;
                var counts=new TreeMap<String,Integer>();
                for (var unit: Groups.unit) counts.merge(unit.type.name,1,Integer::sum);
                throw new AssertionError("MSAV " + mode + " spawned " + Groups.unit.size() + " expected " + expected.size()
                    + " kinds=" + counts + " groups=" + r.spawns.size + " waves=" + r.waves
                    + " teams=" + r.defaultTeam + "/" + r.waveTeam + " active=" + Vars.state.teams.isActive(r.waveTeam)
                    + " cores=" + r.defaultTeam.cores().size + "/" + r.waveTeam.cores().size
                    + " spawns=" + Vars.spawner.countGroundSpawns() + "/" + Vars.spawner.countFlyerSpawns());
            }
            for (int i = 0; i < expected.size(); i++) {
                var u = Groups.unit.index(i);
                var point = expected.get(i);
                error = null;
                check("type", point.kind(), u.type.id);
                check("team", point.team(), u.team.id);
                check("x", point.x(), u.x);
                check("y", point.y(), u.y);
                check("angle", point.angle(), u.rotation);
                if (point.scan() != -1)
                    check("scan", point.scan(), ((Interval)timer.get(u.controller())).getTimes()[0]);
                if (error != null) throw new AssertionError("MSAV " + mode + " unit " + i + " " + error);
            }
        }
    }

    static void check(String field, float rust, float original) {
        if(!(Math.abs(rust-original) <= 0.0005f) && error == null)
            error = field + " Oxide=" + rust + " JAR=" + original;
    }

    static CoreBuild core(int x, int y, short id, Team team) {
        var tile = Vars.world.tile(x,y);
        tile.setBlock(Vars.content.block(id),team,0);
        var core = (CoreBuild)tile.build;
        Vars.state.teams.registerCore(core);
        Vars.indexer.addIndex(tile);
        return core;
    }

    static void setup(int mode, int wave) {
        Groups.clear();
        Time.clear();
        // The three attack fixtures start in a new process after loading
        // an MSAV. Other scenarios advance both clocks together.
        Time.setInternalTime(mode >= 2 && mode <= 4 ? 0 : 240.25);
        Vars.state = new GameState();
        Vars.state.tick = 240.25;
        Vars.indexer = new BlockIndexer();
        var rules = Vars.state.rules;
        rules.waves = mode != 7;
        rules.waveSpacing = 602.5f;
        rules.unitCap = 5000;
        rules.airUseSpawns = mode == 1;
        rules.attackMode = mode >= 2 && mode <= 4;
        rules.wavesSpawnAtCores = mode != 4;
        rules.dropZoneRadius = 8;
        Vars.state.wave = wave;
        Vars.state.wavetime = 345;
        for(int y=0;y<112;y++)for(int x=0;x<128;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Vars.world.tile(8,11).setOverlay(Blocks.spawn);
        Vars.world.tile(106,65).setOverlay(Blocks.spawn);
        Vars.spawner.reset();
        core(17,34,(short)339,Team.sharded);
        var red = core(92,83,(short)340,Team.crux);
        if(mode==2)for(int y=60;y<100;y++)
            Vars.world.tile(86,y).setBlock(Vars.content.block(216),Team.crux,0);
        if(mode==3)red.commandPos = new Vec2(498.25f,411.5f);
        if(mode==6) {
            rules.spawns = new Waves().get();
        } else {
            rules.spawns = new Seq<>();
            for(var type: Vars.content.units()) {
                int id = type.id;
                if(type.internal || (mode>1 && !Set.of(0,1,9,13,15,22,23,52,56).contains(id)))continue;
                SpawnGroup g = new SpawnGroup(type);
                if(rules.attackMode && (id==0 || id==15))g.spawn = red.pos();
                if((rules.attackMode && id==1) || (mode==5 && id==9))g.spawn = Point2.pack(8,11);
                if(mode==5 && (id==1 || id==15))g.spawn = Point2.pack(42,51);
                g.unitScaling = 1000;
                g.unitAmount = mode>=8 ? id%4+1 : mode < 2 ? 1 : 2;
                g.shields = 17;
                g.shieldScaling = 1.5f;
                if(mode>=8 && id%2==0)g.effect=mindustry.content.StatusEffects.boss;
                else if(id%3==0)g.effect = Vars.content.statusEffects().get(13);
                if(id==1)g.team = Team.get(4);
                g.items = new ItemStack(Vars.content.item(3),9999);
                if(id==22 || id==23 || id==1)g.payloads = Seq.with(Vars.content.unit(0),Vars.content.unit(11));
                rules.spawns.add(g);
            }
        }
        if(mode>=8){
            var planet=mode<13 ? mindustry.content.Planets.serpulo:mindustry.content.Planets.erekir;
            rules.sector=planet.sectors.get(planet.startSector);
            rules.planet=planet;
            planet.campaignRules.difficulty=Difficulty.all[(mode-8)%5];
            planet.campaignRules.apply(planet,rules);
        }
        Mathf.rand.setSeed(4910 + mode + wave);
        if(mode == 5) {
            var op = new LExecutor.SpawnWaveI();
            op.natural = new LVar("natural");
            op.x = new LVar("x");
            op.y = new LVar("y");
            op.natural.setbool(false);
            op.x.setnum(42.375);
            op.y.setnum(51.625);
            op.run(null);
        } else {
            Vars.logic.runWave();
        }
        if(Vars.state.wave != wave + (mode==5?0:1))
            throw new AssertionError("wave clock");
    }

    static SpawnEffectCallPacket packet(DataInputStream data) throws Exception {
        var frame = data.readNBytes(14);
        var bytes = new ByteArrayInputStream(frame);
        var msg = new SpawnEffectCallPacket();
        msg.read(new Reads(new DataInputStream(bytes)),14);
        msg.handled();
        var out = new ByteArrayOutputStream();
        msg.write(new Writes(new DataOutputStream(out)));
        if(bytes.available()!=0 || !Arrays.equals(frame,out.toByteArray()))
            throw new AssertionError("SpawnEffectCallPacket did not round trip");
        return msg;
    }

    static void run(DataInputStream data) throws Exception {
        int mode=data.readUnsignedByte(), wave=data.readInt();
        float remaining=data.readFloat();
        int n=data.readInt();
        setup(mode, wave);
        if(Vars.state.wavetime!=remaining)throw new AssertionError("mode="+mode+" countdown "+remaining+" vs "+Vars.state.wavetime);
        String name="mode="+mode+" wave="+wave;
        if(Groups.unit.size()!=n)
            throw new AssertionError(name+" count Oxide="+n+" JAR="+Groups.unit.size());
        var timer=AIController.class.getDeclaredField("timer");
        timer.setAccessible(true);
        int failures=0;
        for(int i=0;i<n;i++) {
            error=null;
            Unit u=Groups.unit.index(i);
            var p=packet(data);
            check("type",p.u.id,u.type.id);
            check("x",p.x,u.x);
            check("y",p.y,u.y);
            check("rotation",p.rotation,u.rotation);
            check("team",data.readUnsignedByte(),u.team.id);
            check("health",data.readFloat(),u.health);
            check("shield",data.readFloat(),u.shield);
            check("item",data.readShort(),u.stack.amount>0?u.stack.item.id:-1);
            check("amount",data.readInt(),u.stack.amount);
            int carried=data.readUnsignedByte();
            var payloads=u instanceof Payloadc pc ? pc.payloads() : null;
            check("cargo",carried,payloads==null ? 0 : payloads.size);
            for(int j=0;j<carried;j++)
                check("payload",data.readShort(),((UnitPayload)payloads.get(j)).unit.type.id);
            int effects=data.readUnsignedByte();
            check("status count",effects,Vars.content.statusEffects().count(e->u.getDuration(e)>0));
            for(int j=0;j<effects;j++){
                var e=Vars.content.statusEffects().get(data.readShort());
                check(e.name,data.readFloat(),u.getDuration(e));
            }
            float scan=data.readFloat(),stride=data.readFloat();
            if (mode >= 2 && mode <= 4) attacks.computeIfAbsent(mode, unused -> new ArrayList<>())
                .add(new Start(u.type.id, u.team.id, u.x, u.y, u.rotation, scan));
            if(scan!=-1)check("scan",scan,((Interval)timer.get(u.controller())).getTimes()[0]);
            if(stride!=-1)check("stride",stride,((Legsc)u).totalLength());
            if(error!=null){
                if(failures++<3)System.err.println(name+" unit "+i+" "+u.type+" "+error);
                errors++;
            }
        }
        error=null;
        check("RNG",data.readFloat(),Mathf.rand.nextFloat());
        if(error!=null){System.err.println(name+" "+error);errors++;}
        units+=n;
        cases++;
    }

    static int children(DataInputStream data) throws Exception {
        var timer=AIController.class.getDeclaredField("timer");
        timer.setAccessible(true);
        int count=0;
        while(data.available()>0){
            Groups.clear();
            Time.clear();
            Time.time=300.5f;
            Vars.state=new GameState();
            Vars.state.rules.waves=true;
            Vars.state.rules.unitCap=5000;
            Vars.world.resize(40,40).fill();
            for(int i=0;i<40*40;i++)Vars.world.tiles.setPuddle(i,null);
            int seed=data.readInt(),kind=data.readShort();
            Team team=Team.get(data.readUnsignedByte());
            Unit u=Vars.content.unit(kind).spawn(team,data.readFloat(),data.readFloat(),113);
            Mathf.rand.setSeed(seed);
            u.kill();
            if(Groups.unit.size()!=(kind==57 ? 5 : 0))throw new AssertionError("death seed="+seed);
            if(data.readInt()!=Vars.state.stats.enemyUnitsDestroyed)throw new AssertionError("kills seed="+seed);
            error=null;
            int n=data.readInt();
            int actual=Groups.all.count(e -> e instanceof Puddle);
            if(n!=actual)throw new AssertionError("death seed="+seed+" puddles Rust="+n+" JAR="+actual);
            for(int i=0;i<n;i++){
                var tile=Vars.world.tile(data.readInt());
                var p=mindustry.entities.Puddles.get(tile);
                if(p==null || p.liquid.id!=data.readShort())throw new AssertionError("puddle seed="+seed+" "+tile);
                check("amount",data.readFloat(),p.amount);
                spills++;
            }
            for(int i=0;i<Groups.unit.size();i++){
                var child=Groups.unit.index(i);
                if(child.type.id!=56 || child.team!=Team.crux)throw new AssertionError(child);
                check("x",data.readFloat(),child.x);
                check("y",data.readFloat(),child.y);
                check("heading",data.readFloat(),child.rotation);
                check("clock",data.readFloat(),((Interval)timer.get(child.controller())).getTimes()[0]);
                count++;
            }
            check("RNG",data.readFloat(),Mathf.rand.nextFloat());
            if(error!=null)throw new AssertionError("death seed="+seed+" "+error);
        }
        return count;
    }

    static int checkShockwaves(Path dir) throws Exception {
        int cleared=0;
        Vars.world.resize(128,112);
        try(var data=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("wave-shock.bin"))))) {
            while(data.available()>0) {
                Groups.clear();
                Time.clear();
                Vars.state=new GameState();
                Vars.indexer=new BlockIndexer();
                Vars.state.rules.waveTeam=Team.crux;
                float radius=data.readFloat();
                Vars.state.rules.dropZoneRadius=radius;
                for(int y=0;y<112;y++) for(int x=0;x<128;x++)
                    Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
                var tiles=new Tile[data.readUnsignedByte()];
                for(int i=0;i<tiles.length;i++) {
                    var t=tiles[i]=Vars.world.tile(data.readInt());
                    var block=Vars.content.block(data.readShort());
                    t.setBlock(block,Team.get(data.readUnsignedByte()),0);
                }
                Vars.spawner.doShockwave(32f,32f);
                for(var t:tiles) {
                    boolean gone=t.build==null || t.build.dead;
                    if(gone!=data.readBoolean()) {
                        throw new AssertionError("spawn radius "+radius+" at "+t.x+","+t.y+" removed="+gone);
                    }
                    if(gone)cleared++;
                }
            }
        }
        return cleared;
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckPathfinder.init(128,112);
        Vars.collisions = new EntityCollisions();
        Vars.fogControl = new FogControl();
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        Vars.spawner = new WaveSpawner();
        Vars.logic = new Logic();
        Core.audio = new arc.mock.MockAudio();
        Core.camera = new arc.graphics.Camera();
        Core.graphics = new arc.mock.MockGraphics();
        Groups.resize(-250,-250,1600,1600);
        var input = Files.newInputStream(Path.of(args[0],"wave-deployment.bin"));
        try(var data=new DataInputStream(new BufferedInputStream(input))) {
            while(data.available()>0)run(data);
        }
        int spawned;
        var children=Files.newInputStream(Path.of(args[0],"wave-children.bin"));
        try(var data=new DataInputStream(new BufferedInputStream(children))) {
            spawned=children(data);
        }
        if(errors>0)throw new AssertionError(errors+" wave deployment errors");
        int cleared = checkShockwaves(Path.of(args[0]));
        savedAttacks(Path.of(args[0]));
        CheckSpawnPush.run(args[0]);
        System.out.println("OK wave deployment build="+Version.buildString()+" cases="+cases+" units="+units+" children="+spawned+" puddles="+spills+" cleared="+cleared+" maps="+attacks.size());
    }
}
