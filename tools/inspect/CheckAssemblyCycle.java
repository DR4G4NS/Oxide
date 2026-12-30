import arc.Core;
import arc.util.Time;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Blocks;
import mindustry.content.Liquids;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;
import mindustry.world.blocks.units.UnitAssembler;
import mindustry.world.blocks.units.UnitAssembler.UnitAssemblerBuild;

/** Step independent consumers and production using exactly the external inputs sent to Rust. */
public final class CheckAssemblyCycle {
    static int scenario, tick, errors, steps, completed, blocked, active, snapshots, spawns;
    static final class AssemblerNet extends mindustry.net.Net {
        byte[] record=new byte[0];
        AssemblerNet(){super(null);}
        public boolean active(){return true;}
        public boolean server(){return true;}
        public boolean client(){return false;}
        public void send(Object packet,boolean reliable){
            if(!(packet instanceof UnitSpawnCallPacket spawn) || reliable || record.length!=0)
                throw new AssertionError("unexpected assembler release "+packet);
            var bytes=new ByteArrayOutputStream();
            bytes.write(getPacketId(spawn));
            spawn.write(new Writes(new DataOutputStream(bytes)));
            record=bytes.toByteArray();
            spawns++;
        }
    }
    static final Set<String> seen = new HashSet<>();
    static void fail(String field, String detail) {
        if (seen.add(scenario + "/" + field) && seen.size() <= 35)
            System.err.println("cycle " + scenario + " tick=" + tick + " " + field + " " + detail);
        errors++;
    }
    static void expect(String name, float jar, float oxide) {
        if (jar != oxide)
            fail(name, "jar=" + jar + " oxide=" + oxide);
    }
    static void flag(String name, boolean jar, boolean oxide) {
        if (jar != oxide)
            fail(name, "jar=" + jar + " oxide=" + oxide);
    }
    static void readSnapshot(UnitAssemblerBuild live, DataInputStream input) throws Exception {
        // PayloadSeq writes an ObjectIntMap. The JVM does not promise a stable
        // entry order, so compare the complete tail after the official read.
        byte[] bytes = new byte[input.readUnsignedShort()];
        input.readFully(bytes);
        var in = new DataInputStream(new ByteArrayInputStream(bytes));
        var b = (UnitAssemblerBuild) live.block.newBuilding().create(live.block, live.team);
        b.read(new Reads(in), live.version());
        if (in.read() != -1)
            throw new IOException("trailing building data");
        expect("progress field", live.progress, b.progress);
        expect("payload angle", live.payRotation, b.payRotation);
        if (b.payload != null || !b.payVector.isZero() || b.commandPos != null)
            fail("extra payload or command", "");
        var idsField = UnitAssemblerBuild.class.getDeclaredField("readUnits");
        idsField.setAccessible(true);
        var ids = (arc.struct.IntSeq) idsField.get(b);
        expect("drones", live.units.size, ids.size);
        for (int i = 0; i < ids.size; i++) expect("drone id", -100 - i, ids.get(i));
        expect("quantity", live.blocks.total(), b.blocks.total());
        for (var stack : live.plan().requirements)
            expect("payload", live.blocks.get(stack.item), b.blocks.get(stack.item));
        snapshots++;
    }
    static void run(DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Time.time = 4800;
        Time.delta = 1;
        Vars.state = new GameState();
        Vars.indexer = new BlockIndexer();
        Vars.world.setGenerating(true);
        for (int y = 0; y < 40; y++)
            for (int x = 0; x < 40; x++) Vars.world.tiles.set(x, y, new Tile(x, y, 33, 0, 0));
        var team = Team.sharded;
        var tile = Vars.world.tile(20, 20);
        var block = (UnitAssembler) Vars.content.block(in.readUnsignedShort());
        tile.setBlock(block, team, in.readUnsignedByte());
        var b = (UnitAssemblerBuild) tile.build;
        var scale = Building.class.getDeclaredField("timeScale");
        scale.setAccessible(true);
        scale.setFloat(b, in.readFloat());
        var rules = Vars.state.rules;
        rules.unitCostMultiplier = in.readFloat();
        rules.unitFactoryActivationDelay = 12;
        rules.unitCapVariable = false;
        rules.disableUnitCap = false;
        var spawn = b.getUnitSpawn().cpy();
        var dest = Vars.world.tileWorld(spawn.x, spawn.y);
        for (int i = 0; i < block.dronesCreated; i++) {
            var u = block.droneType.create(team);
            u.set(spawn.x + (i == 1 || i == 2 ? -52 : 52), spawn.y + (i >= 2 ? -52 : 52));
            ((BuildingTetherc) u).building(b);
            u.add();
            b.units.add(u);
        }
        for (tick = 0; tick < 480; tick++) {
            Time.delta = in.readFloat();
            Time.time += Time.delta;
            Vars.state.tick += Time.delta;
            rules.unitBuildSpeedMultiplier = in.readFloat();
            b.power.status = in.readFloat();
            float fuel = in.readFloat(), adjusted = in.readFloat();
            b.enabled = in.readBoolean();
            rules.teams.get(team).cheat = in.readBoolean();
            boolean refill = in.readBoolean(), wall = in.readBoolean();
            rules.unitCap = in.readUnsignedByte();
            b.currentTier = in.readUnsignedByte();
            int oriented = in.readUnsignedByte();
            if (wall && dest.block() == Blocks.air)
                dest.setBlock(Blocks.tungstenWallLarge, team, 0);
            if (!wall && dest.block() != Blocks.air)
                dest.setAir();
            if (refill) {
                b.blocks.clear();
                for (var requirement : b.plan().requirements)
                    b.blocks.add(requirement.item, requirement.amount * 2);
            }
            if (fuel >= 0)
                b.liquids.set(Liquids.cyanogen, fuel);
            if (adjusted >= 0)
                b.progress = adjusted;
            for (int i = 0; i < b.units.size; i++)
                b.units.get(i).rotation = 225f + 90f * i + (i >= oriented ? 90f : 0f);
            flag("demand", b.shouldConsumePower && b.shouldConsume(), in.readBoolean());
            b.updateConsumption();
            b.updateTile();
            flag("blocked", b.wasOccupied, in.readBoolean());
            expect("efficiency", b.efficiency, in.readFloat());
            expect("cyanogen", b.liquids.get(Liquids.cyanogen), in.readFloat());
            expect("progress", b.progress, in.readFloat());
            Unit created = null;
            for (Unit u : Groups.unit)
                if (u.type != block.droneType) {
                    if (created != null)
                        fail("duplicate", u.type.name);
                    created = u;
                }
            boolean produced = in.readBoolean();
            flag("release", created != null, produced);
            if (produced) {
                var packet = new AssemblerUnitSpawnedCallPacket();
                packet.tile = tile;
                var buf = new ByteArrayOutputStream();
                var out = new Writes(new DataOutputStream(buf));
                out.b(10);
                packet.write(out);
                if (!Arrays.equals(buf.toByteArray(), in.readNBytes(5)))
                    fail("release packet", "");
                int type = in.readUnsignedShort();
                if (created != null)
                    expect("type", created.type.id, type);
            }
            if (created != null) {
                created.remove();
                completed++;
            }
            if (tick % 8 == 0 || produced)
                readSnapshot(b, in);
            if (b.wasOccupied)
                blocked++;
            if (b.efficiency > 0)
                active++;
            steps++;
        }
    }

    static int delivery(Path path) throws Exception {
        int held = 0;
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))) {
            for (scenario = 0; scenario < 168; scenario++) {
                Groups.clear();
                Vars.state = new GameState();
                Vars.state.rules.unitCap = 100;
                Vars.state.rules.disableUnitCap = true;
                Vars.indexer = new BlockIndexer();
                Vars.world.setGenerating(true);
                for (int y = 0; y < 40; y++)
                    for (int x = 0; x < 40; x++) Vars.world.tiles.set(x, y, new Tile(x, y, 33, 0, 0));
                var tile = Vars.world.tile(20, 20);
                var block = (UnitAssembler) Vars.content.block(in.readUnsignedShort());
                tile.setBlock(block, Team.sharded, 0);
                var b = (UnitAssemblerBuild) tile.build;
                b.currentTier = in.readUnsignedByte();
                for (var stack : b.plan().requirements) b.blocks.add(stack.item, stack.amount);
                var dest = Vars.world.tile(29, 20);
                var receiver = Vars.content.block(in.readUnsignedShort());
                dest.setBlock(receiver, Team.get(in.readUnsignedByte()), 1);
                boolean stored = in.readBoolean();
                int kind = in.readUnsignedShort();
                // Isolate the release itself from the preceding space check.
                int id=in.readInt();
                long seed=in.readLong(), next=in.readLong();
                mindustry.entities.EntityGroup.checkNextId(id-1);
                var net=new AssemblerNet();
                var old=Vars.net;
                Vars.net=net;
                arc.math.Mathf.rand.setSeed(seed);
                b.spawned();
                Vars.net=old;
                if(arc.math.Mathf.rand.nextLong()!=next)fail("random state",block.name);
                if(dest.build==null) throw new IOException("missing receiver "+scenario+" "+receiver.name);
                var cargo = dest.build.getPayload();
                flag("transfer to " + receiver.name, cargo != null, stored);
                expect("world count", Groups.unit.size(), stored ? 0 : 1);
                if (cargo instanceof mindustry.world.blocks.payloads.UnitPayload item) {
                    expect("stored", item.unit.type.id, kind);
                    held++;
                } else if (cargo != null)
                    fail("cargo type", receiver.name);
                for (Unit u : Groups.unit) expect("world", u.type.id, kind);
                var unit=cargo instanceof mindustry.world.blocks.payloads.UnitPayload item?item.unit:Groups.unit.first();
                if(unit.id!=id)fail("created ID",unit.id+" expected "+id);
                expect("x",unit.x,in.readFloat());
                expect("y",unit.y,in.readFloat());
                expect("rotation",unit.rotation,in.readFloat());
                expect("stride",unit instanceof Legsc legs && unit.isAdded()?legs.totalLength():-1f,in.readFloat());
                byte[] rust=in.readNBytes(in.readUnsignedShort());
                int offset=Arrays.mismatch(rust,net.record);
                if(offset>=0)fail("spawn",unit.type+" "+receiver.name+" offset="+offset);
                if (b.blocks.any() || b.progress != 0f)
                    fail("release state", receiver.name);
            }
            if (in.read() != -1)
                throw new IOException("trailing output data");
        }
        return held;
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckPathfinder.init(40, 40);
        Vars.collisions = new mindustry.entities.EntityCollisions();
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        Core.audio = new arc.mock.MockAudio();
        Core.graphics = new arc.mock.MockGraphics();
        Core.camera = new arc.graphics.Camera();
        Groups.resize(-250, -250, 1000, 1000);
        try (var input = new DataInputStream(
                 new BufferedInputStream(Files.newInputStream(Path.of(args[0], "assembly-cycle.bin"))))) {
            for (scenario = 0; scenario < 24; scenario++) run(input);
            if (input.read() != -1)
                throw new IOException("trailing assembly cycle data");
        }
        int cases = scenario;
        int held = delivery(Path.of(args[0], "assembly-output.bin"));
        if (errors > 0 || spawns != 158 || held != 10 || completed != 72 || blocked != 208 || snapshots != 1512 || active != 9344)
            throw new AssertionError("cycle errors=" + errors + " completed=" + completed
                + " blocked=" + blocked + " snapshots=" + snapshots + " active=" + active);
        System.out.println("OK assembler spawns="+spawns+" seeded="+(held+spawns));
        System.out.println("OK assembly cycle build=" + Version.buildString() + " cases=" + cases
            + " ticks=" + steps + " released=" + completed + " blocked=" + blocked
            + " snapshots=" + snapshots + " active=" + active + " deliveries=168 held=" + held);
    }
}
