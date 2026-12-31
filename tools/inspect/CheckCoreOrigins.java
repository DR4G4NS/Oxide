import arc.math.geom.Vec2;
import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.entities.EntityCollisions;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.blocks.units.UnitAssembler.UnitAssemblerBuild;

/** A core hull is also a regular unit type. Only an actual core spawn
 * gets the clearance exemption and disappears without its player. */
public final class CheckCoreOrigins {
    static int checks, blockers, despawns;
    static void resume(Path dir, String name) throws Exception {
        CheckWorldSave.load(dir.resolve(name));
        var before = Groups.unit.copy();
        if(before.size!=12) throw new AssertionError(name+" bodies "+before.size);
        for(int i=0;i<6;i++){
            var a=before.get(i);
            var b=before.get(i+6);
            if(a.type!=b.type || a.spawnedByCore || !b.spawnedByCore || a.isPlayer() || b.isPlayer())
                throw new AssertionError(name+" pair "+i+" "+a+" "+b);
        }
        var normal=Vars.net;
        var bytes=new ByteArrayOutputStream();
        var out=Writes.get(new DataOutputStream(bytes));
        Vars.net=new Net(null){
            public boolean active(){return true;}
            public boolean client(){return false;}
            public boolean server(){return true;}
            public void send(Object message,boolean reliable){
                if(message instanceof UnitDespawnCallPacket p){
                    if(!reliable) throw new AssertionError("unreliable despawn");
                    out.b(Net.getPacketId(p));
                    p.write(out);
                    despawns++;
                }
            }
        };
        Time.delta=1f;
        Vars.state.teams.updateTeamStats();
        Groups.unit.update();
        Groups.unit.update();
        if(Groups.unit.size()!=6) throw new AssertionError(name+" survivors="+Groups.unit.size());
        for(int i=0;i<6;i++){
            if(Groups.unit.index(i)!=before.get(i))throw new AssertionError(name+" changed order");
        }
        byte[] expected=Files.readAllBytes(dir.resolve("despawns.bin"));
        if(!Arrays.equals(expected,bytes.toByteArray())) throw new AssertionError(name+" RPC order "+
            Arrays.toString(expected)+" vs "+Arrays.toString(bytes.toByteArray()));
        Vars.net=normal;
    }

    static void clearance(Path dir) throws IOException {
        Groups.clear();
        var tile=Vars.world.tile(20,20);
        UnitAssemblerBuild assembler=null;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("clearance.bin"))))){
            for(int i=0;i<576;i++){
                var block=Vars.content.block(in.readShort());
                if(assembler==null || block!=assembler.block){
                    tile.setBlock(block,Team.sharded,0);
                    assembler=(UnitAssemblerBuild)tile.build;
                }
                var u=Vars.content.unit(in.readShort()).create(Team.crux);
                u.elevation=in.readFloat();
                Vec2 spawn=assembler.getUnitSpawn().cpy();
                u.set(spawn.x+in.readFloat(),spawn.y);
                u.spawnedByCore=in.readBoolean();
                u.add();
                Groups.unit.updatePhysics();
                boolean rust=in.readBoolean(), jar=assembler.checkSolid(spawn,false);
                if(rust!=jar)throw new AssertionError(block+" "+u.type+" core="+u.spawnedByCore+
                    " elevation="+u.elevation+" x="+u.x+" Rust="+rust+" JAR="+jar);
                u.remove();
                if(jar)blockers++;
                checks++;
            }
            if(in.read()!=-1||blockers==0) throw new AssertionError("trailing or empty clearance");
        }
    }

    record Spawn(int kind, int cls, int team, float x, float y, float health) {}

    static void cropped(Path dir) throws Exception {
        Spawn expected = null;
        for (String name : List.of("cropped.msav", "cropped-160.9.msav", "cropped-160.5.msav")) {
            CheckWorldSave.load(dir.resolve(name));
            if (Vars.world.width()!=4 || Vars.world.height()!=4 || Groups.unit.size()!=1)
                throw new AssertionError(name+" geometry or bodies");
            Unit u = Groups.unit.first();
            Spawn observed = new Spawn(u.type.id, u.classId(), u.team.id, u.x, u.y, u.health);
            if (expected == null) expected = observed;
            if (!expected.equals(observed) || !u.spawnedByCore || u.isPlayer() || u.dead)
                throw new AssertionError(name+" origin "+observed+" vs "+expected);
            var normal = Vars.net;
            var removed = new ArrayList<Integer>();
            Vars.net = new Net(null) {
                public boolean active(){return true;}
                public boolean client(){return false;}
                public boolean server(){return true;}
                public void send(Object packet,boolean reliable) {
                    if (packet instanceof UnitDespawnCallPacket p) {
                        if (!reliable) throw new AssertionError("unreliable despawn");
                        removed.add(p.unit.id);
                    }
                }
            };
            int id = u.id;
            Time.delta = 1f;
            Vars.state.teams.updateTeamStats();
            Groups.unit.update();
            if (Groups.unit.size()!=0 || !removed.equals(List.of(id)))
                throw new AssertionError(name+" first turn removed "+removed+" for "+id);
            Groups.unit.update();
            if (Groups.unit.size()!=0 || removed.size()!=1)
                throw new AssertionError(name+" duplicate avatar");
            Vars.net = normal;
        }
    }

    public static void main(String[] args) throws Exception {
        var dir=Path.of(args[0]);
        Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods=new mindustry.mod.Mods();
        Vars.collisions=new EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        resume(dir,"origins.msav");
        resume(dir,"origins-json.msav");
        clearance(dir);
        cropped(dir);
        System.out.println("OK core origins build="+Version.buildString()+" despawns="+despawns+
            " clearance="+checks+" blocked="+blockers+" cropped=3");
    }
}
