import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.content.Blocks;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Observe weapon targets after the processor returns the unit to its team. */
public final class CheckReleasedTargets {
    private final Map<String, Integer> diff = new TreeMap<>();
    private int kind, mode, step, turns, shooting, free, mounts;

    private void check(String field, float rust, float jar){
        if(Math.abs(rust - jar) <= .0005f) return;
        var key = kind + "/" + mode + "/" + field;
        if(diff.merge(key, 1, Integer::sum) == 1)
            System.err.println(key + " step=" + step + " Rust=" + rust + " JAR=" + jar);
    }

    private void flag(DataInputStream in, String field, boolean value) throws IOException {
        check(field, in.readBoolean() ? 1 : 0, value ? 1 : 0);
    }

    private void sample(DataInputStream in) throws Exception {
        CheckMounts.reset();
        Time.time = 0;
        Time.setInternalTime(0);
        kind = in.readShort();
        mode = in.readUnsignedByte();
        var type = Vars.content.unit(kind);
        for(int y = 5; y <= 15; y++)
            for(int x = 5; x <= 15; x++)
                Vars.world.tiles.set(x,y,new Tile(x,y,type.naval ? 22 : 33,0,0));
        var unit = type.create(Team.sharded);
        unit.id = 121;
        unit.set(80,80);
        unit.rotation = 0;
        unit.add();
        unit.updateLastPosition();
        for(var m : unit.mounts) m.reload = 90;
        var exec = CheckLogicControl.executor(unit);
        exec.thisv = CheckLogicControl.obj(Vars.world.build(2,2));
        var wall = Vars.world.tile(15,12);
        var other = Vars.content.unit(0).create(mode == 3 ? Team.sharded : Team.crux);
        var shot = Bullet.create();
        Object target;
        if(mode <= 3 || mode == 9){
            other.id = 212;
            other.set(96,112);
            other.add();
            other.updateLastPosition();
            target = other;
        }else if(mode == 4 || mode == 5 || mode >= 10){
            wall.setBlock(Blocks.copperWall,Team.crux,0);
            Vars.indexer.addIndex(wall);
            target = wall.build;
        }else{
            shot.team = mode == 7 ? Team.sharded : Team.crux;
            shot.type = other.type.weapons.first().bullet;
            shot.hitSize = shot.type.hitSize;
            shot.set(96,112);
            shot.updateLastPosition();
            if(mode != 8) shot.add();
            target = shot;
        }
        for(step = 0; step < 24; step++){
            Time.delta = in.readFloat();
            float x = in.readFloat(), y = in.readFloat();
            if(other.isAdded()){
                if(mode == 2 && step == 5) other.remove();
                else other.set(x,y);
            }
            if(((mode == 5 || mode == 10) && step == 5) || (mode == 11 && step == 1)){
                Vars.indexer.removeIndex(wall);
                wall.setAir();
                wall.setBlock(Blocks.copperWall,mode == 5 ? Team.sharded : Team.crux,0);
                Vars.indexer.addIndex(wall);
            }
            shot.set(x,y);
            Groups.bullet.updatePhysics();
            Mathf.rand.setSeed(1L);
            if(step == 0){
                if(mode == 8) CheckLogicOrders.issue(exec,"target 12 14 1");
                else CheckLogicTargets.issue(exec,target,true);
            }
            if(step == 2) CheckLogicOrders.issue(exec,"unbind 0 0 0");
            Time.update();
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            unit.update();
            if((unit.controller() instanceof LogicAI) != (step < 2))
                throw new AssertionError("controller " + kind + "/" + mode + "/" + step);
            flag(in, "firing", unit.isShooting);
            check("x", in.readFloat(), unit.x);
            check("y", in.readFloat(), unit.y);
            check("rotation", in.readFloat(), unit.rotation);
            check("aimX", in.readFloat(), unit.aimX);
            check("aimY", in.readFloat(), unit.aimY);
            turns++;
            if(unit.isShooting){
                shooting++;
                if(step >= 2) free++;
            }
            if(in.readUnsignedByte() != unit.mounts.length) throw new AssertionError("mount count");
            for(var m : unit.mounts){
                flag(in,"shoot",m.shoot);
                flag(in,"rotate",m.rotate);
                check("mx",in.readFloat(),m.aimX);
                check("my",in.readFloat(),m.aimY);
                check("angle",in.readFloat(),m.rotation);
                check("warmup",in.readFloat(),m.warmup);
                mounts++;
            }
        }
        if(wall.build != null){
            Vars.indexer.removeIndex(wall);
            wall.setAir();
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicOrders.init();
        CheckControllerTurns.setup();
        var t = new CheckReleasedTargets();
        var path = Path.of(args[0]).resolve("released-" + Version.buildString() + ".bin");
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            while(in.available() > 0) t.sample(in);
        }
        var msg = "released turns=" + t.turns + " shooting=" + t.shooting +
            " free=" + t.free + " mounts=" + t.mounts;
        if(t.turns != 6624 || t.shooting != 2936 || t.free != 2432 ||
            t.mounts != 25056 || !t.diff.isEmpty())
            throw new AssertionError(msg + " differences=" + t.diff);
        System.out.println("OK " + msg);
    }
}
