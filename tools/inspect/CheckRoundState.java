import arc.Core;
import arc.Events;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.game.EventType.*;
import mindustry.gen.*;
import mindustry.net.*;
import mindustry.world.Tile;

/** Replay the dedicated-server state check in paused games. No client UI,
 * entity movement, or wave timer can obscure the tested boundary. */
public final class CheckRoundState {
    static int winner, victories, captures, steps, changes;
    static String context;
    static Net recipient;
    static final List<Object> sent = new ArrayList<>();
    static final ArcNetProvider.PacketSerializer codec = new ArcNetProvider.PacketSerializer();
    static void eq(String field, Object rust, Object jar){
        if(!Objects.equals(rust, jar)) throw new AssertionError(context + " " + field + " Rust=" + rust + " JAR=" + jar);
    }
    static void init(Path folder) throws Exception {
        Version.init();
        Core.files = new arc.mock.MockFiles();
        CheckPathfinder.init(40, 40);
        Core.settings.setDataDirectory(new arc.files.Fi(folder.toFile()));
        Core.graphics = new arc.mock.MockGraphics();
        Core.audio = new arc.mock.MockAudio();
        Core.camera = new arc.graphics.Camera();
        Vars.collisions = new mindustry.entities.EntityCollisions();
        Vars.universe = new Universe();
        Vars.spawner = new mindustry.ai.WaveSpawner();
        Vars.netClient = new NetClient();
        Vars.netServer = new NetServer();
        recipient = Vars.net;
        Vars.net = new Net(null) {
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public void send(Object message, boolean reliable){
                if(message instanceof UpdateGameOverCallPacket || message instanceof SetRulesCallPacket
                    || message instanceof SectorCaptureCallPacket || message instanceof ClearObjectivesCallPacket){
                    if(!reliable) throw new AssertionError("unreliable round control");
                    sent.add(message);
                }
            }
        };
        Vars.logic = new Logic();
        Groups.resize(-200,-200,720,720);
        Events.on(GameOverEvent.class, event -> {
            winner = event.winner.id;
            victories++;
            Call.updateGameOver(event.winner);
        });
        Events.on(SectorCaptureEvent.class, event -> captures++);
    }
    static void step(DataInputStream in) throws Exception {
        sent.clear();
        Vars.logic.update();
        var r = Vars.state.rules;
        eq("gameOver h="+Vars.state.enemies+" u="+Groups.unit.size()+" winner="+winner,in.readBoolean(),Vars.state.gameOver);
        eq("winner", (int)in.readShort(),winner);
        eq("waves",in.readBoolean(),r.waves);
        eq("attackMode",in.readBoolean(),r.attackMode);
        eq("processors",in.readBoolean(),r.disableWorldProcessors);
        eq("waveAI",in.readBoolean(),r.waveTeam.isAI());
        eq("playerAI",in.readBoolean(),r.defaultTeam.isAI());
        for(var team:new Team[]{r.defaultTeam,r.waveTeam,Team.neoplastic,Team.get(255)})
            eq("cap "+team.id,in.readInt(),mindustry.entities.Units.getCap(team));
        eq("frames",in.readUnsignedByte(),sent.size());
        for(Object expected:sent){
            int size = in.readUnsignedShort();
            var buf = ByteBuffer.wrap(in.readNBytes(size));
            var server = Vars.net;
            Packet packet;
            try{
                Vars.net = recipient;
                packet = (Packet)codec.read(buf);
                eq("trailing",buf.remaining(),0);
                packet.handled();
            }finally{
                Vars.net = server;
            }
            eq("class",packet.getClass(),expected.getClass());
            if(packet instanceof UpdateGameOverCallPacket p) eq("wire winner",p.winner.id,winner);
            if(packet instanceof SetRulesCallPacket p){
                eq("wire waves",p.rules.waves,r.waves);
                eq("wire attack",p.rules.attackMode,r.attackMode);
                eq("wire sector",p.rules.sector,r.sector);
                changes++;
            }
        }
        steps++;
    }
    static void run(DataInputStream in) throws Exception {
        Groups.clear();
        Vars.state = new GameState();
        Vars.state.set(GameState.State.paused);
        Vars.indexer = new mindustry.ai.BlockIndexer();
        Vars.spawner = new mindustry.ai.WaveSpawner();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++) Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var r = Vars.state.rules;
        r.unitCap = 17;
        r.unitCapVariable = false;
        context = in.readUTF();
        winner = -1;
        r.defaultTeam = Team.get(in.readUnsignedByte());
        r.waveTeam = Team.get(in.readUnsignedByte());
        r.waves = in.readBoolean();
        r.attackMode = in.readBoolean();
        r.pvp = in.readBoolean();
        r.editor = in.readBoolean();
        r.canGameOver = in.readBoolean();
        r.infiniteResources = in.readBoolean();
        r.disableUnitCap = in.readBoolean();
        r.winWave = in.readInt();
        Vars.state.wave = in.readInt();
        String sector = in.readUTF();
        if(!sector.isEmpty()){
            var parts = sector.split("-");
            var planet = Vars.content.planets().find(p -> p.name.equals(parts[0]));
            r.sector = planet.sectors.get(Integer.parseInt(parts[1]));
            r.sector.info = new SectorInfo();
        }
        if(in.readBoolean()) Vars.spawner.getSpawns().add(Vars.world.tile(2,2));
        if(in.readBoolean()) mindustry.content.UnitTypes.dagger.create(r.waveTeam).add();
        int count = in.readUnsignedByte();
        for(int n=0;n<count;n++){
            var team = Team.get(in.readUnsignedByte());
            var tile = Vars.world.tile(in.readInt());
            tile.setBlock(Vars.content.block(339),team,0);
            tile.build.onProximityUpdate();
            Vars.indexer.addIndex(tile);
        }
        step(in);
        if(in.readBoolean()){
            context += " after removal";
            if(r.waveTeam.core()!=null) r.waveTeam.core().tile.setAir();
            step(in);
        }
    }
    public static void main(String[] args) throws Exception {
        Path dir=Path.of(args[0]);
        init(dir);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("rounds.bin"))))){
            eq("preset table",in.readUTF(),InspectCampaign.sectors());
            while(in.available()>0) run(in);
        }
        if(victories==0 || captures==0 || changes==0)throw new AssertionError("empty round coverage");
        System.out.println("OK round state build="+Version.buildString()+" sectors=95 steps="+steps
            +" winners="+victories+" captures="+captures+" secondPhase="+changes);
        CheckOccupation.run(dir);
    }
}
