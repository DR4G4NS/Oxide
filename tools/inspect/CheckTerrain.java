import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.entities.EntityCollisions;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.Unit;
import mindustry.gen.Groups;
import mindustry.world.Tile;

/** Compares real movement components against the authoritative Rust tick. */
public final class CheckTerrain {
    static void init() {
        CheckLogicControl.init();
        Vars.collisions = new EntityCollisions();
        Core.audio = new arc.mock.MockAudio();
        Core.camera = new arc.graphics.Camera();
        Time.delta = 1f;
    }

    static void equal(String label, float rust, float actual) {
        if (rust != actual) throw new AssertionError(label+" Oxide="+rust+" JAR="+actual);
    }

    static void movement(Path dir) throws IOException {
        int count = 0;
        try (var data = new DataInputStream(Files.newInputStream(dir.resolve("terrain-speed.bin")))) {
            for (int floor : new int[]{21,22,23,24,25,26,27,28,29,30,33,42,58,59,74,75}) {
                Vars.world.tiles.set(16,16,new Tile(16,16,floor,0,0));
                for (var type : Vars.content.units()) {
                    Unit unit = type.create(Team.sharded);
                    unit.set(128f,128f);
                    for (float height : new float[]{0f,0.0005f,0.001f,0.089f,0.09f,0.5f,1f}) {
                        unit.elevation = height;
                        String label = type.name+" floor="+floor+" elevation="+height;
                        equal(label+" speed",data.readFloat(),unit.speed());
                        equal(label+" drag",data.readFloat(),unit.isGrounded() ? unit.floorOn().dragMultiplier : 1f);
                        if (data.readBoolean() != unit.canDrown()) throw new AssertionError(label+" canDrown");
                        ++count;
                    }
                }
            }
            if (data.read() != -1) throw new AssertionError("Trailing terrain data");
        }
        System.out.println("OK Unit.speed and terrain cases="+count);
    }

    static void shoreline(Path dir) throws IOException {
        int count = 0;
        try (var data = new DataInputStream(Files.newInputStream(dir.resolve("shoreline.bin")))) {
            for (int radius : new int[]{-1,0,1,2,3,4,6,8,12}) {
                for (int y=0; y<32; ++y) for (int x=0; x<32; ++x)
                    Vars.world.tiles.set(x,y,new Tile(x,y,x<=16+radius ? 21 : 33,0,0));
                for (int id : new int[]{0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,20,25,38,39,40,41,42,43,44,45,47,48,49,56,57}) {
                    for (float rotation : new float[]{0f,45f,90f}) {
                        Unit u = Vars.content.unit(id).create(Team.sharded);
                        u.set(128f,128f);
                        u.rotation = rotation;
                        u.controller(new AIController(){ @Override public void updateUnit(){} });
                        u.add();
                        if (id>=56) u.vel.set(0.2f,0f);
                        u.update();
                        String label = u.type.name+" at radius "+radius+" rotation "+rotation;
                        equal(label+" drowned",data.readFloat(),u.drownTime);
                        equal(label+" speed after update",data.readFloat(),u.speed());
                        u.remove();
                        ++count;
                    }
                }
            }
            if (data.read() != -1) throw new AssertionError("Trailing shoreline data");
        }
        System.out.println("OK Unit.update shoreline contacts="+count);
    }

    static void drowning(Path dir) throws IOException {
        try (var data = new DataInputStream(Files.newInputStream(dir.resolve("drown.bin")))) {
            for (int floor : new int[]{21,24,28,29,30,59}) {
                Unit u=Vars.content.unit(0).create(Team.sharded);
                u.set(128f,128f);
                u.add();
                for (int tick=1; tick<=480; ++tick) {
                    boolean dry = tick >= 81 && tick <= 120;
                    Vars.world.tiles.set(16,16,new Tile(16,16,dry ? 33 : floor,0,0));
                    u.elevation = tick >= 161 && tick <= 200 ? 0.001f : 0f;
                    if (!u.dead) u.updateDrowning();
                    equal("floor "+floor+" tick "+tick,data.readFloat(),u.dead ? -1f : u.drownTime);
                }
                if (!u.dead || u.isAdded() || mindustry.gen.Groups.unit.getByID(u.id) != null)
                    throw new AssertionError("Unit not removed after drowning on floor "+floor);
            }
            if (data.read() != -1) throw new AssertionError("Trailing drowning data");
        }
        System.out.println("OK drowning, recovery and removal floors=6 ticks=480");
    }

    static void randomness(Path dir) throws IOException {
        try (var data = new DataInputStream(Files.newInputStream(dir.resolve("game-rand.bin")))) {
            for(int i=0;i<8;++i) {
                long seed = data.readLong();
                var rand = new arc.math.Rand(seed);
                for(int n=1;n<=256;++n) {
                    long a = rand.getState(0), b = rand.getState(1);
                    var restored = new arc.math.Rand(1L);
                    restored.setState(a,b);
                    long sample = data.readLong();
                    if (sample != rand.nextLong() || sample != restored.nextLong()
                        || data.readFloat()!=rand.nextFloat() || data.readDouble()!=rand.nextDouble()
                        || data.readInt()!=rand.nextInt(n) || data.readFloat()!=rand.range(12.5f)) {
                        throw new AssertionError("Rand seed="+seed+" step="+n);
                    }
                    var prior=arc.math.Mathf.rand;
                    arc.math.Mathf.rand=rand;
                    try{
                        double prob=data.readDouble();
                        if(data.readBoolean()!=arc.math.Mathf.chance(prob))
                            throw new AssertionError("chance seed="+seed+" step="+n);
                    }finally{
                        arc.math.Mathf.rand=prior;
                    }
                    var peek=new arc.math.Rand(rand.getState(0),rand.getState(1));
                    if(data.readLong()!=peek.nextLong())throw new AssertionError("chance draws "+n);
                }
            }
            if(data.read()!=-1) throw new AssertionError("Trailing Rand data");
        }
        System.out.println("OK Rand seed and restore cases=2048");
    }

    static void walking(Path dir) throws IOException {
        for (int y=0;y<32;++y) for(int x=0;x<32;++x) {
            int floor = x>=13 && x<=16 ? 21 : x>=19 && x<=24 ? 29 : 33;
            Vars.world.tiles.set(x,y,new Tile(x,y,floor,0,0));
        }
        float error = 0f;
        try (var data = new DataInputStream(Files.newInputStream(dir.resolve("stride.bin")))) {
            for(int id : new int[]{9,11,12,13,14,43,44,45,47,48}) {
                Unit u = Vars.content.unit(id).create(Team.sharded);
                var walker = (mindustry.gen.Legsc)u;
                u.set(80f,128f);
                u.rotation = 0f;
                u.controller(new AIController(){ @Override public void updateUnit(){} });
                u.id = 7100+id;
                arc.math.Mathf.rand.setSeed(u.id);
                u.add();
                for(int tick=0;tick<480;++tick) {
                    // Control the translation sample before LegsComp advances the feet.
                    u.set(80f+tick*0.25f,128f);
                    u.updateLastPosition();
                    if(tick>0) {
                        u.x -= 0.25f;
                        u.vel.set(0.25f,0f);
                    }
                    u.update();
                    String label = u.type.name+" tick "+tick;
                    equal(label+" progress",data.readFloat(),u.drownTime);
                    equal(label+" stride",data.readFloat(),walker.totalLength());
                    equal(label+" deep floor",data.readShort(),u.drownFloor() == null ? 0 : u.drownFloor().id);
                    for(var leg : walker.legs()) {
                        float x=data.readFloat(), y=data.readFloat();
                        error=Math.max(error,Math.max(Math.abs(x-leg.base.x),Math.abs(y-leg.base.y)));
                        if(!(error<0.001f)) throw new AssertionError(label+" foot Oxide="+x+","+y+" JAR="+leg.base+" max="+error);
                    }
                }
                u.remove();
            }
            if(data.read()!=-1) throw new AssertionError("Trailing walker data");
        }
        System.out.println("OK crossing channels walkers=10 ticks=480 max-foot-error="+error);
    }

    static void occupied(Path dir) throws IOException {
        int deaths=0, flight=0, ground=0, errors=0;
        Vars.spawner=new mindustry.ai.WaveSpawner();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Groups.resize(-200,-200,800,800);
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("unit-terrain.bin")))){
            while(in.available()>0){
                var team=Team.get(in.readUnsignedByte());
                int kind=in.readShort(),floor=in.readShort(),block=in.readShort();
                float height=in.readFloat();
                Groups.clear();
                Time.clear();
                Vars.state=new mindustry.core.GameState();
                Vars.state.rules.unitCap=1000;
                Vars.state.rules.waves=true;
                Vars.indexer=new mindustry.ai.BlockIndexer();
                for(int y=0;y<32;y++)for(int x=0;x<32;x++)
                    Vars.world.tiles.set(x,y,new Tile(x,y,floor,0,0));
                if(block!=0)Vars.world.tile(16,16).setBlock(Vars.content.block(block),Team.sharded);
                var u=Vars.content.unit(kind).create(team);
                u.set(128,128);
                u.add();
                if(team==Team.sharded){
                    var pilot=mindustry.gen.Player.create();
                    pilot.team(team);
                    pilot.unit(u);
                }
                u.updateLastPosition();
                Time.delta=1;
                Time.update();
                Groups.unit.updatePhysics();
                Vars.state.teams.updateTeamStats();
                u.update();
                float actual=u.dead?-1:u.elevation;
                if(actual!=height){
                    if(errors++<15)System.err.println(team+" "+u.type+" floor="+floor+" block="+block+
                        " Rust="+height+" JAR="+actual);
                }
                if(u.dead)deaths++;
                else if(u.isFlying())flight++;
                else ground++;
            }
        }
        System.out.println("occupied deaths="+deaths+" flying="+flight+" grounded="+ground);
        if(errors>0)throw new AssertionError(errors+" different terrain outcomes");
    }

    public static void main(String[] args) throws Exception {
        init();
        Path dir = Path.of(args[0]);
        movement(dir);
        shoreline(dir);
        drowning(dir);
        randomness(dir);
        walking(dir);
        occupied(dir);
    }
}
