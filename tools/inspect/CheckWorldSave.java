import arc.Core;
import arc.mock.MockApplication;
import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.zip.InflaterInputStream;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.io.SaveIO;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;
import mindustry.entities.units.BuildPlan;
import mindustry.net.Net;
import mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild;
import mindustry.world.blocks.units.UnitAssembler;
import mindustry.world.blocks.units.UnitAssembler.UnitAssemblerBuild;
import mindustry.world.blocks.units.UnitAssemblerModule.UnitAssemblerModuleBuild;

/** Decode complete Oxide saves with the official save loader and continue live buildings. */
public final class CheckWorldSave {
    static void load(Path path) throws IOException {
        try (var in = new InflaterInputStream(Files.newInputStream(path))) {
            SaveIO.load(in, Vars.world.context);
        }
    }

    static void checkFire(Path dir) throws IOException {
        load(dir.resolve("fire-and-puddle.msav"));
        var f=mindustry.entities.Fires.get(26,8);
        if (f==null || !f.isAdded() || f.lifetime!=1053.25f || f.time!=217.5f || f.x!=208f || f.y!=64f)
            throw new AssertionError("Fire lost in MSAV");
        var puddle=mindustry.entities.Puddles.get(Vars.world.tile(23,7));
        if (puddle==null || puddle.liquid!=Liquids.slag || puddle.x!=180f || puddle.y!=56f)
            throw new AssertionError("Spread position lost in MSAV");
        f.update();
        if (f.time<=217.5f) throw new AssertionError("Fire clock stopped after load");
        System.out.println("OK full MSAV burning tile and off-center puddle");
    }

    static void checkBannedFactory(Path dir) throws IOException {
        load(dir.resolve("factory-banned.msav"));
        var build = (UnitFactoryBuild)Vars.world.build(44, 104);
        if (!UnitTypes.dagger.isBanned() || build.block != Blocks.groundFactory
            || build.currentPlan != -1 || build.progress != 0f || build.payload != null)
            throw new AssertionError("factory ban missing in full MSAV");
        build.currentPlan = 0;
        build.updateTile();
        if (build.currentPlan != -1) throw new AssertionError("banned plan active");
        var in = new DataInputStream(new ByteArrayInputStream(Files.readAllBytes(dir.resolve("factory-banned.bin"))));
        build.readSync(Reads.get(in), build.version());
        if (in.available() != 0 || build.currentPlan != -1 || build.efficiency != 0f)
            throw new AssertionError("banned plan on the wire");
        Vars.state.rules.bannedUnits.clear();
        for (int tick = 360; tick < 600; tick++) {
            build.updateConsumption();
            build.updateTile();
        }
        if (build.currentPlan != -1 || build.progress != 0f || build.payload != null
            || build.items.get(Items.lead) != 10 || build.items.get(Items.silicon) != 10)
            throw new AssertionError("unexpected factory restart after rule change");
        System.out.println("OK full MSAV factory deselection ticks=600");
    }

    // These fixtures have two entries in PayloadSeq followed by an 8-byte
    // rally point. Arc iterates the entries by object hash. Only reorder
    // complete (type, id, count) records, retaining every serialized byte.
    static void orderInventory(byte[] data){
        int start=data.length-8-2*7;
        if(start<2 || data[start-2]!=-1 || data[start-1]!=-2)
            throw new AssertionError("expected two typed payload entries");
        if(java.util.Arrays.compareUnsigned(data,start,start+7,data,start+7,start+14)>0){
            for(int i=start;i<start+7;i++){
                byte v=data[i]; data[i]=data[i+7]; data[i+7]=v;
            }
        }
    }

    static void checkAssemblerSync(Path dir,int block,int tier,int index,Building build) throws IOException {
        var data=new ByteArrayOutputStream();
        build.writeSync(new arc.util.io.Writes(new DataOutputStream(data)));
        var name="assembler-"+block+"-"+tier+"-"+index+".bin";
        var expected=Files.readAllBytes(dir.resolve(name));
        var actual=data.toByteArray();
        if(build instanceof UnitAssemblerBuild){
            orderInventory(expected);
            orderInventory(actual);
        }
        int diff=java.util.Arrays.mismatch(expected,actual);
        if(diff>=0)throw new AssertionError(name+" after load differs at "+diff+" Rust length="+
            expected.length+" JAR length="+actual.length);
    }

    static void checkAssemblers(Path dir) throws IOException {
        Vars.collisions=new mindustry.entities.EntityCollisions();
        for (int block = 393; block <= 395; block++) {
            for (int tier = 0; tier < 2; tier++) {
                load(dir.resolve("assembler-" + block + "-" + tier + ".msav"));
                var assembler = (UnitAssemblerBuild)Vars.world.build(20, 20);
                var plan = ((UnitAssembler)Vars.content.block(block)).plans.get(tier);
                var unit = plan.requirements.get(0).item;
                var wall = plan.requirements.get(1).item;
                if (assembler.block.id != block || assembler.progress != 0.375f
                    || assembler.getPayloads().get(unit) != 2 || assembler.getPayloads().get(wall) != 3
                    || assembler.commandPos == null || !assembler.commandPos.equals(new arc.math.geom.Vec2(210f, 75f))
                    || assembler.liquids.get(Liquids.cyanogen) != 37f
                    || !assembler.payVector.equals(new arc.math.geom.Vec2(-13f, 2f)) || assembler.payRotation != 95f
                    || assembler.payload == null || assembler.payload.content() != (tier == 0 ? unit : wall))
                    throw new AssertionError("assembler state " + block + " tier " + tier);
                if(!assembler.units.isEmpty())throw new AssertionError("early drone binding");
                checkAssemblerSync(dir,block,tier,0,assembler);
                float delta=Time.delta;
                try{
                    Time.delta=0f;
                    assembler.updateTile();
                }finally{
                    Time.delta=delta;
                }
                if(assembler.units.size!=1 || assembler.units.first().id!=803)
                    throw new AssertionError("missing first-update drone");
                checkAssemblerSync(dir,block,tier,1,assembler);
                if (tier == 1) {
                    var module = (UnitAssemblerModuleBuild)Vars.world.build(38, 20);
                    checkAssemblerSync(dir,block,tier,2,module);
                    if (module.payload == null || module.payload.content() != unit
                        || !module.payVector.equals(new arc.math.geom.Vec2(4f, -1f)) || module.payRotation != 183f)
                        throw new AssertionError("module state " + block);
                }
                var drone = Groups.unit.getByID(803);
                if (!(drone instanceof BuildingTetherPayloadUnit tether) || tether.building() != assembler)
                    throw new AssertionError("assembler tether " + drone);
            }
        }
        System.out.println("OK full MSAV assembler tiers=6 snapshots=15 payloads, progress, rally and drones");
    }

    static void equal(float rust, float java, int tick, String field) {
        if (!(Math.abs(java - rust) < 0.001f)) {
            throw new AssertionError("tick=" + tick + " " + field + " Oxide=" + rust + " JAR=" + java);
        }
    }

    static void compareUnit(Unit unit, int tick, DataInputStream trace) throws IOException {
        equal(trace.readFloat(), unit.x, tick, "unit.x");
        equal(trace.readFloat(), unit.y, tick, "unit.y");
        equal(trace.readFloat(), unit.rotation, tick, "unit.rotation");
        var target = unit.command().targetPos;
        if (target == null || target.y != 900f || unit.type != UnitTypes.dagger) {
            throw new AssertionError("lost rally at tick=" + tick + " unit=" + unit + " target=" + target);
        }
        equal(trace.readFloat(), target.x, tick, "unit.rally");
    }

    static void checkFactoryReload(UnitFactoryBuild build, int tick) {
        if (build.commandPos == null || build.commandPos.x != 620f || build.commandPos.y != 900f)
            throw new AssertionError("factory rally at " + tick);
        if (tick == 360) {
            if (build.payload == null || build.payload.unit.command().targetPos == null
                || build.payload.unit.command().targetPos.x != 500f || build.payVector.x != 12f)
                throw new AssertionError("held unit lost original rally at " + tick);
        } else if (build.payload != null || build.items.get(Items.silicon) != 0 || build.items.get(Items.lead) != 0) {
            throw new AssertionError("unexpected held payload at " + tick);
        }
    }

    static void checkFactoryCycle(Path dir) throws IOException {
        load(dir.resolve("factory-cycle-start.msav"));
        UnitFactoryBuild build = (UnitFactoryBuild)Vars.world.build(44, 104);
        var gate = (mindustry.world.blocks.defense.Door.DoorBuild)Vars.world.build(46, 104);
        int releases = 0;
        try (var trace = new DataInputStream(Files.newInputStream(dir.resolve("factory-cycle.bin")))) {
            for (int tick = 1; tick <= 840; tick++) {
                if (tick == 265) build.commandPos = new arc.math.geom.Vec2(620f, 900f);
                if (tick == 285) {
                    Vars.state.rules.unitCap = 0;
                    gate.open = true;
                }
                if (tick == 400) Vars.state.rules.unitCap = 2;
                Time.delta = 1f;
                Time.time += 1f;
                Vars.state.tick += 1f;
                build.power.status = 1f;
                int before = Groups.unit.size();
                build.updateConsumption();
                build.updateTile();
                equal(trace.readFloat(), build.progress, tick, "progress");
                equal(trace.readInt(), build.items.get(Items.silicon), tick, "silicon");
                equal(trace.readInt(), build.items.get(Items.lead), tick, "lead");
                equal(trace.readFloat(), build.payVector.x, tick, "payVector.x");
                equal(trace.readFloat(), build.payVector.y, tick, "payVector.y");
                equal(trace.readFloat(), build.payRotation, tick, "payRotation");
                if (trace.readBoolean() != (build.payload != null)) throw new AssertionError("held tick=" + tick);
                if (build.payload != null) compareUnit(build.payload.unit, tick, trace);
                if (trace.readBoolean() != (Groups.unit.size() > before)) throw new AssertionError("release tick=" + tick);
                if (Groups.unit.size() > before) {
                    if (Groups.unit.size() != before + 1) throw new AssertionError("duplicate release");
                    var unit = Groups.unit.index(before);
                    compareUnit(unit, tick, trace);
                    unit.x = 480f;
                    releases++;
                }
                if (tick == 360 || tick == 720) {
                    try (var sync = new DataInputStream(Files.newInputStream(dir.resolve("factory-cycle-" + tick + ".bin")))) {
                        build.readSync(Reads.get(sync), build.version());
                        if (sync.read() != -1) throw new AssertionError("unread factory sync");
                    }
                    checkFactoryReload(build, tick);
                    load(dir.resolve("factory-cycle-" + tick + ".msav"));
                    build = (UnitFactoryBuild)Vars.world.build(44, 104);
                    checkFactoryReload(build, tick);
                    if (Groups.unit.size() != releases) throw new AssertionError("lost units after MSAV");
                    if (tick == 720) {
                        var targets = new java.util.HashSet<Float>();
                        for (var unit : Groups.unit) targets.add(unit.command().targetPos.x);
                        if (!targets.equals(java.util.Set.of(500f, 620f))) throw new AssertionError("released rallies " + targets);
                    }
                }
            }
            if (trace.read() != -1 || releases != 2) throw new AssertionError("factory trajectory");
        }
        System.out.println("OK UnitFactory ticks=840 door, cap, two rallies, two snapshots and Save13");
    }

    static void setup(Path dir) throws Exception {
        Vars.headless = true;
        Core.app = new MockApplication();
        Core.audio = new arc.mock.MockAudio();
        Core.camera = new arc.graphics.Camera();
        Core.graphics = new arc.mock.MockGraphics();
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new GameState();
        Vars.content.init();
        Vars.world = new World();
        Vars.net = new Net(null);
        Vars.customMapDirectory = new arc.files.Fi(dir.toFile());
        Vars.maps = new mindustry.maps.Maps();
        Vars.waves = new Waves();
        Vars.player = Player.create();
        Groups.init();
        Vars.indexer = new BlockIndexer();
        Vars.spawner = new WaveSpawner();
        Vars.controlPath = new ControlPathfinder();
        Vars.pathfinder = new Pathfinder();
        Vars.logic = new Logic();
        Time.delta = 1f;
    }

    static void checkWorkTime(Path dir) throws IOException {
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("work-time.bin")))){
            for(String label:new String[]{"site-place","site-break"}){
                load(dir.resolve(label+".msav"));
                var b=(ConstructBuild)Vars.world.build(44,104);
                if(b.current.id!=221 || b.progress!=in.readFloat() || Vars.state.rules.buildCostMultiplier!=0.75f
                        || b.buildCost!=b.current.buildTime*0.75f)throw new AssertionError(label+" read");
                Vars.state.rules.buildCostMultiplier=2f;
                var unit=UnitTypes.poly.create(b.team);
                unit.set(b.x,b.y);
                if(b.team.core()==null){
                    var origin=Vars.world.tile(20,20);
                    origin.setBlock(Blocks.coreShard,b.team,0);
                    Vars.state.teams.registerCore((mindustry.world.blocks.storage.CoreBlock.CoreBuild)origin.build);
                }
                for(var req:b.current.requirements)b.team.core().items.set(req.item,100);
                unit.add();
                unit.addBuild(label.equals("site-place")?new BuildPlan(44,104,0,b.current):new BuildPlan(44,104));
                Time.delta=1f;
                unit.updateBuildLogic();
                float expected=in.readFloat();
                if(expected!=b.progress)throw new AssertionError(label+" Rust="+expected+" JAR="+b.progress);
                unit.remove();
            }
            if(in.read()!=-1)throw new AssertionError("trailing site work");
        }
        System.out.println("OK two native construction times");
    }

    public static void main(String[] args) throws Exception {
        setup(Path.of(args[0]));
        checkFactoryCycle(Path.of(args[0]));
        checkBannedFactory(Path.of(args[0]));
        checkAssemblers(Path.of(args[0]));
        checkFire(Path.of(args[0]));
        checkWorkTime(Path.of(args[0]));
    }
}
