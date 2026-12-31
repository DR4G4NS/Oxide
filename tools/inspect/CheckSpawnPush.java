import arc.math.Mathf;
import arc.struct.Seq;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.Blocks;
import mindustry.core.GameState;
import mindustry.game.*;
import mindustry.gen.Groups;
import mindustry.world.Tile;

/** Observe unit updates while the wave clock is stopped. Spawn markers
 * still affect velocity, including at the edge of two overlapping zones. */
final class CheckSpawnPush {
    static void run(String dir)throws Exception{
        if(Vars.spawner==null)Vars.spawner=new WaveSpawner();
        Vars.indexer=new BlockIndexer();
        Vars.world.resize(40,40).fill();
        Groups.resize(-48,-48,416,416);
        int errors=0,eligible=0,moving=0,remoteMoving=0;
        int[] counts=new int[10];
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(dir,"spawn-push.bin"))))){
            for(int i=0;i<780;i++){
                boolean remote=in.readBoolean();
                Groups.clear();
                Time.clear();
                Time.setInternalTime(240);
                Time.time=240;
                int mode=in.readUnsignedByte(),kind=in.readShort(),id=in.readInt();
                float x=in.readFloat(),y=in.readFloat();
                // Keep tile callbacks off until the previous footprint has
                // been replaced. Otherwise an old neighbour registers the
                // previous case's core in the new team's collection.
                Vars.world.beginMapLoad();
                Vars.world.resize(40,40);
                Vars.state=new GameState();
                var r=Vars.state.rules;
                r.pvp=true;
                r.unitCap=100;
                r.waveTimer=false;
                Vars.state.wavetime=1200;
                r.waves=mode!=0;
                r.attackMode=mode==5 || mode==7;
                r.dropZoneRadius=mode==9?15:32;
                r.waveTeam=mode==8?Team.sharded:Team.crux;
                r.spawns=new Seq<>();
                if(mode!=1 && (mode<5 || mode>7))r.spawns.add(new SpawnGroup(Vars.content.unit(0)));
                for(int ty=0;ty<40;ty++)for(int tx=0;tx<40;tx++)
                    Vars.world.tiles.set(tx,ty,new Tile(tx,ty,33,0,0));
                Vars.world.tile(16,16).setOverlay(Blocks.spawn);
                if(mode==3)Vars.world.tile(22,19).setOverlay(Blocks.spawn);
                Vars.world.setGenerating(false);
                Vars.spawner.reset();
                if(mode==5 || mode==6){
                    var tile=Vars.world.tile(35,35);
                    tile.setBlock(Blocks.coreShard,Team.crux,0);
                    Vars.state.teams.registerCore((mindustry.world.blocks.storage.CoreBlock.CoreBuild)tile.build);
                }
                if(Team.crux.cores().size!=(mode==5 || mode==6?1:0))
                    throw new AssertionError("unexpected core in case "+i);
                Mathf.rand.setSeed(725);
                var u=Vars.content.unit(kind).create(mode==4?Team.crux:Team.sharded);
                u.set(x,y);
                u.id=id;
                u.rotation=0;
                u.add();
                u.updateLastPosition();
                if(remote){
                    var p=mindustry.gen.Player.create();
                    p.id=71;
                    p.team(u.team);
                    p.con=new CheckPlayerMotion.Local();
                    p.con.player=p;
                    p.add();
                    u.spawnedByCore=kind==35 || kind==58;
                    p.unit(u);
                    u.snapSync();
                    if(!u.isAdded() || !u.isRemote())throw new AssertionError("remote body missing");
                }
                if(!remote && Vars.state.hasSpawns() && u.team!=r.waveTeam && u.hittable())eligible++;
                for(int tick=1;tick<=5;tick++){
                    Time.delta=mode==9?0.5f:1f;
                    Time.update();
                    Vars.state.teams.updateTeamStats();
                    Groups.bullet.updatePhysics();
                    Groups.unit.updatePhysics();
                    Groups.unit.update();
                    if(u.vel.len2()>0.00001f){
                        if(remote)remoteMoving++;else moving++;
                    }
                    int k=0;
                    String error="";
                    for(float jar:new float[]{u.x,u.y,u.vel.x,u.vel.y}){
                        float rust=in.readFloat();
                        if(!(Math.abs(jar-rust)<0.0005f))error+=" #"+k+" Rust="+rust+" JAR="+jar;
                        k++;
                    }
                    if(!error.isEmpty()){
                        errors++;
                        if(++counts[mode]<=3)System.err.println("remote="+remote+" mode="+mode+" kind="+kind+" x="+x+" y="+y+" tick="+tick+error);
                    }
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing spawn forces");
        }
        System.out.println("Spawn push cases=780 ticks=3900 eligible="+eligible+" moving="+moving+" pilotMotion="+remoteMoving);
        if(eligible!=216 || moving!=651 || remoteMoving!=170)throw new AssertionError("spawn coverage");
        if(errors!=0)throw new AssertionError(errors+" differing spawn turns "+java.util.Arrays.toString(counts));
    }
}
