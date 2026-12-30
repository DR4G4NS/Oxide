import arc.math.geom.Vec2;
import arc.util.io.Reads;
import arc.util.io.Writes;
import mindustry.io.TypeIO;
import java.io.*;
import java.nio.file.*;
import java.util.concurrent.*;
import mindustry.Vars;
import mindustry.ai.types.CommandAI;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.input.InputHandler;
import mindustry.world.Tile;

/** Compare complete multi-packet orders through the original InputHandler. */
public final class CheckFormation {
    static int count, clipped, descending, nativeReads;

    // A cold load uses a new controller. A queued position survives
    // even though a group belongs to the live command instance.
    static void nativeController(byte[] rust, CommandAI ai, String at) throws IOException {
        var bytes = new ByteArrayOutputStream();
        TypeIO.writeController(Writes.get(new DataOutputStream(bytes)), ai);
        int first = java.util.Arrays.mismatch(rust, bytes.toByteArray());
        if(first != -1) throw new AssertionError(at+" different controller byte "+first);
        var stream = new DataInputStream(new ByteArrayInputStream(rust));
        var restored = (CommandAI)TypeIO.readController(Reads.get(stream), null);
        if(stream.read() != -1 || restored.group != null || !ai.targetPos.equals(restored.targetPos)
            || restored.commandQueue.size != 1 || !ai.commandQueue.first().equals(restored.commandQueue.first()))
            throw new AssertionError(at+" native formation restart");
        nativeReads++;
    }

    static void trace(DataInputStream in,Player player) throws Exception {
        int floor=in.readShort();
        boolean obstacles=in.readBoolean();
        int n=in.readInt();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++){
            int block=obstacles && y%7!=0 && (x==22||x==13)?80:0;
            Vars.world.tiles.set(x,y,new Tile(x,y,floor,0,block));
        }
        CheckPathfinder.pack();
        var units=new Unit[n];
        for(int i=0;i<n;i++){
            var u=Vars.content.unit(in.readShort()).create(Team.sharded);
            units[i]=u;
            u.id=in.readInt();
            u.set(in.readFloat(),in.readFloat());
            if(in.readBoolean()){
                u.health=-1f;
                descending++;
            }
            Groups.unit.add(u);
        }
        int groups=in.readInt();
        for(int i=0;i<groups;i++){
            int[] ids=new int[in.readInt()];
            for(int j=0;j<ids.length;j++)ids[j]=in.readInt();
            InputHandler.commandUnits(player,ids,null,null,new Vec2(156.5f,151.25f),false,i+1==groups);
        }
        // The executor is serial. Its barrier runs after all submitted formations.
        Vars.mainExecutor.submit(()->{}).get(5,TimeUnit.SECONDS);
        var finish=CommandAI.class.getDeclaredMethod("finishPath");
        finish.setAccessible(true);
        for(int i=0;i<n;i++){
            var u=units[i];
            var ai=u.command();
            String at="formation "+count+" n="+n+" i="+i+" "+u.type;
            if(ai.group==null || !ai.group.valid)throw new AssertionError(at+" missing group");
            CheckTerrain.equal(at+" layer",in.readByte(),u.collisionLayer());
            byte[] controller = new byte[in.readUnsignedShort()];
            in.readFully(controller);
            CheckTerrain.equal(at+" target x",156.5f,ai.targetPos.x);
            CheckTerrain.equal(at+" target y",151.25f,ai.targetPos.y);
            var old=ai.group.originalPositions;
            var pos=ai.group.positions;
            int k=ai.groupIndex*2;
            CheckTerrain.equal(at+" original x",in.readFloat(),old[k]);
            CheckTerrain.equal(at+" original y",in.readFloat(),old[k+1]);
            CheckTerrain.equal(at+" x",in.readFloat(),pos[k]);
            CheckTerrain.equal(at+" y",in.readFloat(),pos[k+1]);
            if(old[k]!=pos[k] || old[k+1]!=pos[k+1])clipped++;
            InputHandler.commandUnits(player,new int[]{u.id},null,null,new Vec2(123.5f,120.25f),true,true);
            nativeController(controller,ai,at);
            finish.invoke(ai);
            CheckTerrain.equal(at+" queued x",in.readFloat(),ai.group.positions[k]);
            CheckTerrain.equal(at+" queued y",in.readFloat(),ai.group.positions[k+1]);
            InputHandler.commandUnits(player,new int[]{u.id},null,null,new Vec2(222f,120.25f),true,true);
            if(ai.commandQueue.size!=1)throw new AssertionError(at+" missing queue");
            if(u.health>0)u.vel.set(.625f,-.375f);
            InputHandler.setUnitStance(player,new int[]{u.id},mindustry.ai.UnitStance.stop,u.id%2==0);
            if(ai.commandQueue.any()||ai.targetPos!=null||ai.attackTarget!=null)
                throw new AssertionError(at+" retained order");
            CheckTerrain.equal(at+" stopped vx",in.readFloat(),u.vel.x);
            CheckTerrain.equal(at+" stopped vy",in.readFloat(),u.vel.y);
            count++;
            Groups.unit.remove(u);
        }
    }
    // Rust restarts five times. Compare every subsequent motion sample
    // with a single uninterrupted match, including automatic promotion.
    static int march(Path folder, Player player) throws Exception {
        Vars.state = new mindustry.core.GameState();
        Vars.state.rules.unitCap = 100;
        Groups.init();
        Groups.resize(-250, -250, 820, 820);
        for(int y = 0; y < 40; y++) for(int x = 0; x < 40; x++){
            Vars.world.tiles.set(x, y, new Tile(x, y, 33, 0, 0));
        }
        CheckPathfinder.pack();
        Vars.controlPath = new mindustry.ai.ControlPathfinder();
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        Vars.unitPhysics.init();
        var file = folder.resolve("group-march-" + Version.buildString() + ".bin");
        int samples = 0;
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))){
            int[] ids = new int[6];
            var squad = new Unit[ids.length];
            for(int i = 0; i < squad.length; i++){
                var u = Vars.content.unit(i % 2 == 0 ? 0 : 15).create(Team.sharded);
                squad[i] = u;
                u.id = ids[i] = in.readInt();
                u.set(54 + 12 * i, 80 + 5 * i);
                u.rotation = 0f;
                u.add();
                u.updateLastPosition();
            }
            InputHandler.commandUnits(player, java.util.Arrays.copyOf(ids, 2), null, null,
                new Vec2(228, 138), false, false);
            InputHandler.commandUnits(player, java.util.Arrays.copyOfRange(ids, 2, 6), null, null,
                new Vec2(228, 138), false, true);
            Vars.mainExecutor.submit(() -> {}).get(5, TimeUnit.SECONDS);
            InputHandler.commandUnits(player, ids, null, null, new Vec2(72, 246), true, true);
            Vars.mainExecutor.submit(() -> {}).get(5, TimeUnit.SECONDS);
            // The Flare's wobble phase uses both the clock and entity ID.
            arc.util.Time.time = 1000f;
            arc.util.Time.setInternalTime(1000);
            for(int tick = 1; tick < 449; tick++){
                arc.Events.fire(mindustry.game.EventType.Trigger.update);
                Vars.state.updateId++;
                arc.util.Time.delta = 1f;
                Vars.state.teams.updateTeamStats();
                arc.util.Time.update();
                Vars.unitPhysics.begin();
                Groups.unit.updatePhysics();
                Groups.unit.update();
                CheckPathfinder.work();
                if(tick < 9) continue;
                for(var u : squad){
                    var ai = u.command();
                    String at = "march tick=" + tick + " " + u.type + " id=" + u.id;
                    CheckTerrain.equal(at + " x", in.readFloat(), u.x);
                    CheckTerrain.equal(at + " y", in.readFloat(), u.y);
                    CheckTerrain.equal(at + " vx", in.readFloat(), u.vel.x);
                    CheckTerrain.equal(at + " vy", in.readFloat(), u.vel.y);
                    CheckTerrain.equal(at + " heading", in.readFloat(), u.rotation);
                    var destination = ai.targetPos == null ? new Vec2() : ai.targetPos.cpy();
                    if(ai.group != null){
                        int p = ai.groupIndex * 2;
                        destination.add(ai.group.positions[p], ai.group.positions[p + 1]);
                    }
                    CheckTerrain.equal(at + " target x", in.readFloat(), destination.x);
                    CheckTerrain.equal(at + " target y", in.readFloat(), destination.y);
                    CheckTerrain.equal(at + " queue", in.readUnsignedByte(), ai.commandQueue.size);
                    samples++;
                }
            }
            if(in.read() != -1) throw new AssertionError("trailing formation samples");
        }
        return samples;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        Vars.mainExecutor=Executors.newSingleThreadExecutor();
        var player=Player.create();
        int resumed;
        player.name="formation";
        player.team(Team.sharded);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"formation-"+Version.buildString()+".bin"))))){
            while(in.available()>0)trace(in,player);
            new CheckOrderTargets().run(Path.of(args[0]), player);
            resumed = march(Path.of(args[0]), player);
        }finally{
            Vars.mainExecutor.shutdownNow();
        }
        System.out.println("OK command formations build="+Version.buildString()+" members="+count+" clipped="+clipped+" descending="+descending+" stopped="+count+" native="+nativeReads+" resumed="+resumed);
    }
}
