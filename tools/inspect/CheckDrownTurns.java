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
import mindustry.world.Tile;

/** Crossing deep tiles must advance the random stream seen by the next
 * unit and by state snapshots, including on a headless server. */
final class CheckDrownTurns {
    static int sequence,uid;
    static void run(String path) throws Exception {
        int errors=0, draws=0, dry=0, wet=0, gone=0;
        var saved=Vars.net;
        Vars.net=new mindustry.net.Net(null){
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public void send(Object message, boolean reliable){
                if(message instanceof mindustry.gen.UnitDeathCallPacket p){
                    if(!reliable || p.uid!=uid)throw new AssertionError("wrong unit death");
                    sequence=sequence*10+1;
                }else if(message instanceof mindustry.gen.UnitDestroyCallPacket p){
                    if(!reliable || p.uid!=uid)throw new AssertionError("wrong unit destruction");
                    sequence=sequence*10+2;
                }
            }
        };
        Vars.indexer=new BlockIndexer();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(path,"drown-turns.bin"))))){
            for(int test=0;test<128;test++){
                int kind=in.readShort(), floor=in.readShort(), mode=in.readUnsignedByte();
                int id=in.readInt();
                float initial=in.readFloat();
                Groups.clear();
                Vars.state=new GameState();
                var rules=Vars.state.rules;
                rules.pvp=true;
                rules.waves=false;
                rules.damageExplosions=false;
                rules.unitCap=100;
                Vars.world.resize(40,40).fill();
                for(int y=0;y<40;y++)for(int x=0;x<40;x++){
                    Vars.world.tiles.set(x,y,new Tile(x,y,x>=16 || mode==0?floor:33,0,0));
                }
                Events.fire(new EventType.WorldLoadEvent());
                Groups.resize(-48,-48,416,416);
                Time.clear();
                Time.setInternalTime(240);
                Time.time=240f;
                Time.delta=1;
                Mathf.rand.setSeed(678);
                sequence=0;
                uid=id;
                var u=Vars.content.unit(kind).create(Team.sharded);
                u.id=id;
                u.set(mode==1?112:144,128);
                u.rotation=0;
                u.add();
                u.updateLastPosition();
                u.drownTime=initial;
                int first=0;
                for(int tick=1;tick<=12;tick++){
                    u.vel.x=in.readFloat();
                    Time.update();
                    Vars.state.teams.updateTeamStats();
                    Groups.bullet.updatePhysics();
                    Groups.unit.updatePhysics();
                    Groups.unit.update();
                    Groups.bullet.update();
                    float rust=in.readFloat(), jar=u.isAdded()?u.drownTime:-1f;
                    if(sequence!=(jar<0?12:0))throw new AssertionError(u.type.name+" sequence="+sequence+" progress="+jar);
                    if(jar<0)gone++;
                    else if(jar==0)dry++;
                    else wet++;
                    long a=in.readLong(), b=in.readLong();
                    boolean random=a!=Mathf.rand.seed0 || b!=Mathf.rand.seed1;
                    if(random)draws++;
                    if(rust!=jar || random){
                        if(first++==0)System.err.println(u.type.name+" floor="+floor+" mode="+mode+
                            " tick="+tick+" drown="+rust+"/"+jar+" random="+random+" first="+a+"/"+Mathf.rand.seed0);
                        errors++;
                    }
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing drowning turns");
        }
        Vars.net=saved;
        System.out.println("OK drowning turns cases=128 ticks=1536 dry="+dry+" wet="+wet+" gone="+gone);
        if(errors!=0)throw new AssertionError(errors+" mismatches including "+draws+" random states");
    }
}
