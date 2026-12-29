import arc.Events;
import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.GameState;
import mindustry.game.*;
import mindustry.gen.Groups;
import mindustry.type.StatusEffect;
import mindustry.world.Tile;

/** Move through a strip of each status floor, then reverse. A stone
 * barrier stops ordinary ground units one tile short of the strip. */
final class CheckFloorTurns {
    static void run(String path)throws Exception{
        Vars.indexer=new BlockIndexer();
        int changed=0,errors=0,affected=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(path,"floor-turns.bin"))))){
            for(int test=0;test<132;test++){
                int floor=in.readShort(),kind=in.readShort();
                boolean wall=in.readBoolean(),reverse=in.readBoolean();
                int id=in.readInt();
                Groups.clear();
                Vars.state=new GameState();
                Vars.state.rules.pvp=true;
                Vars.state.rules.waves=false;
                Vars.state.rules.unitCap=100;
                Vars.world.resize(40,40).fill();
                for(int y=0;y<40;y++)for(int x=0;x<40;x++){
                    Vars.world.tiles.set(x,y,new Tile(x,y,x>=16?floor:33,0,x==15 && wall ? 80 : 0));
                }
                Events.fire(new EventType.WorldLoadEvent());
                Groups.resize(-48,-48,416,416);
                Time.clear();
                Time.setInternalTime(240);
                Time.time=240;
                Time.delta=1;
                Mathf.rand.setSeed(12345);
                var u=Vars.content.unit(kind).create(Team.sharded);
                u.id=id;
                u.set(reverse?136:104,128);
                u.rotation=0;
                u.add();
                u.updateLastPosition();
                u.shield=5f;
                StatusEffect status=Vars.content.block(floor).asFloor().status;
                int tick=0;
                for(float velocity:new float[]{8,16,0,-16,-8}){
                    tick++;
                    u.vel.set(reverse?-velocity:velocity,0);
                    Time.update();
                    Vars.state.teams.updateTeamStats();
                    Groups.bullet.updatePhysics();
                    Groups.unit.updatePhysics();
                    float before=u.getDuration(status);
                    Groups.unit.update();
                    float after=u.getDuration(status);
                    if(after>0)affected++;
                    if(before!=after)changed++;
                    String key="kind="+kind+" floor="+floor+" wall="+wall+" back="+reverse+" tick="+tick;
                    int field=0;
                    for(float v:new float[]{u.x,u.y,u.health,u.shield,after,u.speedMultiplier(),u.reloadMultiplier(),u.dragMultiplier(),u.vel.x}){
                        float rust=in.readFloat();
                        if(!(Math.abs(rust-v)<0.0005f)){
                            errors++;
                            if(errors<=25)System.err.println(key+" #"+field+" Rust="+rust+" JAR="+v);
                        }
                        field++;
                    }
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing floor turns");
        }
        System.out.println("Floor turns cases=132 ticks=660 changes="+changed+" affected="+affected);
        if(changed!=176 || affected!=308)throw new AssertionError("floor coverage");
        if(errors!=0)throw new AssertionError(errors+" differing floor observations");
    }
}
