import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.GameState;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;

/** Two real missile turns and a moving target. The unit and bullet groups
 * both update in their ordinary order, including swap removal. */
final class CheckMissileTurns {
    static void run(String path) throws Exception {
        var next=mindustry.entities.EntityGroup.class.getDeclaredField("lastId");
        next.setAccessible(true);
        var lightning=mindustry.entities.Lightning.class.getDeclaredField("lastSeed");
        lightning.setAccessible(true);
        var input=Path.of(path,"missile-turns-"+Version.buildString()+".bin");
        int errors=0,hits=0,splits=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(input)))){
            for(int n=0;n<42;n++){
                Groups.clear();
                Vars.state=new GameState();
                Vars.state.rules.pvp=true;
                Vars.state.rules.waves=false;
                Vars.state.rules.unitCap=100;
                Vars.indexer=new BlockIndexer();
                int bullet=in.readShort();
                boolean forward=in.readBoolean();
                int slot=in.readUnsignedByte();
                String key="bullet="+bullet+" outgoing="+forward+" slot="+slot;
                Time.clear();
                Time.setInternalTime(240);
                Time.time=240;
                Time.delta=1;
                Mathf.rand.setSeed(1111);
                lightning.setInt(null,0);
                Unit victim=null;
                Unit[] pair=new Unit[2];
                int index=0;
                for(int j=0;j<3;j++){
                    int id=in.readInt();
                    if(j==slot){
                        victim=Vars.content.unit(0).create(Team.crux);
                        victim.id=id;
                        victim.set(forward?136:146,128);
                        victim.vel.x=forward?10:-10;
                        victim.rotation=0;
                        victim.add();
                        victim.updateLastPosition();
                        victim.health=100000;
                        victim.shield=9;
                    }else{
                        next.setInt(null,id);
                        Vars.content.bullet(bullet).create(null,Team.sharded,128,128,0);
                        Unit m=Groups.unit.getByID(id);
                        m.updateLastPosition();
                        pair[index++]=m;
                    }
                }
                Time.update();
                Vars.state.teams.updateTeamStats();
                Groups.bullet.updatePhysics();
                Groups.unit.updatePhysics();
                Groups.unit.update();
                Groups.bullet.update();
                Groups.bullet.collide();
                String err="";
                for(var m:pair){
                    boolean live=in.readBoolean();
                    if(m.dead)hits++;
                    if(live==m.dead)err+=" missile="+m.id+" alive Rust="+live+" JAR="+!m.dead;
                }
                for(float v:new float[]{victim.x,victim.y,victim.health,victim.shield}){
                    float f=in.readFloat();
                    if(!(Math.abs(v-f)<=0.0001f))err+=" Rust="+f+" JAR="+v;
                }
                int children=Groups.unit.count(u->u.type.id==68 && u!=pair[0]&&u!=pair[1]);
                splits+=children;
                int count=in.readShort();
                if(count!=children)err+=" splits="+count+"/"+children;
                if(!err.isEmpty()){
                    errors++;
                    System.err.println(key+err);
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing order data");
        }
        System.out.println("Missile turns cases=42 hits="+hits+" splits="+splits);
        if(errors!=0)throw new AssertionError(errors+" differing passes");
    }
}
