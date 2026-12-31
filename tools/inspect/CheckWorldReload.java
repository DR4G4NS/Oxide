import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.*;
import mindustry.net.Administration.Config;
import mindustry.world.*;
import static mindustry.Vars.*;

/** Observe the normal vanilla path without external assets, including
 * Group membership while the world is on the wire. */
public final class CheckWorldReload {
    static int cases, begins, streams, turns, spawns, arrivals, waiting;
    static int at;
    static byte[] header;
    static String context;

    static void require(boolean ok, String what){
        if(!ok)throw new AssertionError(context+" "+what);
    }

    static void stage(Team team){
        indexer=new BlockIndexer();
        state.rules.waves=false;
        state.rules.env=1;
        state.rules.defaultTeam=team;
        world.tiles=new Tiles(40,40);
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)
            world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Groups.resize(-200,-200,720,720);
        Time.delta=1f;
    }

    static Player pilot(){
        var p=Player.create();
        p.id=73;
        p.name="reload";
        p.admin=true;
        p.color.set(arc.graphics.Color.white);
        p.team(Team.sharded);
        p.con=new CheckPlayerMotion.Local();
        p.con.player=p;
        p.con.hasBegunConnecting=true;
        NetServer.connectConfirm(p);
        return p;
    }

    static void verify(DataInputStream in)throws Exception{
        Groups.clear();
        state=new GameState();
        stage(Team.sharded);
        CheckRespawn.core(Team.sharded,8,8,339);
        var actor=pilot();
        require(!actor.dead(),"outgoing ship");
        int block=in.readShort();
        Team team=Team.get(in.readUnsignedByte());
        int elapsed=in.readUnsignedByte(),mode=in.readUnsignedByte();
        boolean early=in.readBoolean();
        context="case "+cases+" core="+block+" team="+team+" elapsed="+elapsed+" mode="+mode+" early="+early;
        CheckRespawn.context=context;
        NetServer.clientSnapshot(actor,21,actor.unit().id,false,actor.x,actor.y,190,210,
            85,0,0,0,null,true,true,true,true,content.block(216),3,null,0,0,0,0);
        if(elapsed>0){
            actor.clearUnit();
            for(int i=0;i<elapsed;i++)actor.update();
        }
        at=-1;
        header=null;
        var transition=new WorldReloader();
        transition.begin();
        stage(team);
        if(mode==0 || mode==2){
            CheckRespawn.core(team,8,8,block);
            CheckRespawn.core(team,29,28,block);
        }
        transition.end();
        var rust=in.readNBytes(in.readUnsignedShort());
        // The template already supplies Player revision 2 before the body.
        require(header!=null && java.nio.ByteBuffer.wrap(header).getShort()==2,"player revision");
        require(Arrays.equals(rust,0,rust.length,header,2,header.length),
            "header "+Arrays.toString(rust)+" vs "+Arrays.toString(header));
        require(!actor.isAdded() && Groups.player.isEmpty() && Groups.unit.isEmpty()
            && actor.dead() && actor.con.hasConnected && at==-1,"streamed roster");
        if(early)for(int id:new int[]{20,22}){
            NetServer.clientSnapshot(actor,id,-1,true,219,222,250,290,90,0,0,0,null,true,
                true,true,false,content.block(217),1,null,0,0,0,0);
            arrivals++;
        }
        NetServer.connectConfirm(actor);
        NetServer.connectConfirm(actor);
        require(actor.isAdded() && Groups.player.size()==1 && actor.dead() && at==-1,
            "player after confirmation");
        require(actor.con.lastReceivedClientSnapshot==in.readInt(),"sequence");
        CheckRespawn.firstSync(in,actor);
        for(int tick=1;tick<=90;tick++){
            if(mode==1 && tick==22)CheckRespawn.core(team,8,8,block);
            if(mode==2 && tick==17)world.tile(29,28).remove();
            actor.update();
            turns++;
            require(actor.dead()==in.readBoolean(),"dead at tick "+tick);
            require(actor.deathTimer==in.readFloat(),"clock at tick "+tick+" is "+actor.deathTimer);
            if(!actor.dead()){
                require(at==in.readInt() && Groups.unit.size()==1 && actor.unit().spawnedByCore,"spawn RPC");
                CheckRespawn.firstSync(in,actor);
                spawns++;
                break;
            }
            require(at==-1 && Groups.unit.isEmpty(),"early spawn");
        }
        if(actor.dead())waiting++;
        cases++;
    }

    public static void main(String[] args)throws Exception{
        Path folder=Path.of(args[0]);
        CheckRoundState.init(folder);
        Config.showConnectMessages.set(false);
        Config.motd.set("off");
        net=new Net(null) {
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public void send(Object packet,boolean reliable){
                if(packet instanceof WorldDataBeginCallPacket){
                    require(reliable,"world start delivery");
                    begins++;
                }
                if(packet instanceof PlayerSpawnCallPacket spawn){
                    require(reliable && spawn.player.id==73,"spawn delivery");
                    at=spawn.tile.pos();
                }
            }
        };
        netServer=new NetServer(){
            public void sendWorldData(Player p){
                var bytes=new ByteArrayOutputStream();
                p.write(Writes.get(new DataOutputStream(bytes)));
                header=bytes.toByteArray();
                streams++;
            }
        };
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(folder.resolve("reload.bin"))))){
            while(in.available()>0)verify(in);
        }
        require(CheckRespawn.different+CheckRespawn.clocks==0,
            "packets="+CheckRespawn.different+" reloads="+CheckRespawn.clocks);
        require(begins==cases && streams==cases,"missing streams");
        // A first connection already has its spawn due if it never had a core.
        Groups.clear();
        state=new GameState();
        stage(Team.sharded);
        var actor=pilot();
        require(actor.dead(),"initially coreless");
        CheckRespawn.core(Team.sharded,8,8,339);
        actor.update();
        require(!actor.dead(),"new core");
        System.out.println("OK reload build="+Version.buildString()+" streams="+streams+" inputs="+arrivals+
            " ticks="+turns+" spawns="+spawns+" waiting="+waiting+" packets="+CheckRespawn.firstSyncs+
            " mounts="+CheckRespawn.firstMounts);
    }
}
