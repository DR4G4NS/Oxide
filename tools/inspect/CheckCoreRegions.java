import arc.Events;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.*;

/** Real core and building indices with enemy protection and placement limits. */
public final class CheckCoreRegions {
    static int count,accepted,errors;
    static Map<String,Integer> failures=new LinkedHashMap<>();
    static void place(int x,int y,int id,Team team){
        var t=Vars.world.tile(x,y);
        t.setBlock(Vars.content.block(id),team,0);
        if(t.build!=null)t.build.onProximityUpdate();
    }
    static void check(DataInputStream in)throws Exception{
        int mode=in.readUnsignedByte();
        Groups.clear();
        Vars.state=new GameState();
        Vars.state.set(GameState.State.playing);
        var team=mode==12?Team.malis:mode==8||mode==9?Team.crux:Team.sharded;
        var enemy=mode==13?Team.malis:team==Team.sharded?Team.crux:Team.sharded;
        var r=Vars.state.rules;
        r.enemyCoreBuildRadius=mode==0?0f:88f;
        r.waves=mode==8;
        r.pvp=mode==9;
        r.polygonCoreProtection=mode==1||mode==2||mode>=11;
        r.placeRangeCheck=mode>=3&&mode<=7||mode==10||mode==11;
        r.coreCapture=mode==10;
        r.blockLimits.put(Blocks.copperWall,1);
        enemy.rules().protectCores=mode!=2&&mode!=5&&mode!=6;
        enemy.rules().checkPlacement=mode!=4&&mode!=6;
        enemy.rules().extraCoreBuildRadius=mode==7?68:0;
        Vars.world.beginMapLoad();
        for(int y=0;y<144;y++)for(int x=0;x<144;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        if(mode==13)place(104,64,339,enemy);
        place(32,64,339,team);
        if(mode!=13)place(104,64,339,enemy);
        place(10,10,216,team);place(84,38,217,enemy);
        place(91,90,219,enemy);place(53,90,217,Team.derelict);
        Vars.world.setGenerating(false);
        Events.fire(new EventType.WorldLoadEvent());
        Groups.resize(-250,-250,1700,1700);
        Vars.state.teams.updateTeamStats();
        while(true){
            int id=in.readShort();
            if(id<0)break;
            int x=in.readUnsignedByte(),y=in.readUnsignedByte();
            var b=Vars.content.block(id);
            r.planet=id==252||id==374?Planets.erekir:Planets.serpulo;
            r.env=r.planet.defaultEnv;
            boolean allowed=Build.validPlace(b,team,x,y,0);
            if(in.readBoolean()!=allowed){
                String label="mode="+mode+" "+b.name+"="+allowed;
                if(!failures.containsKey(label))System.err.println(label+" x="+x+" y="+y);
                failures.merge(label,1,Integer::sum);
                errors++;
            }
            count++;
            if(allowed)accepted++;
        }
    }
    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        Vars.spawner=new mindustry.ai.WaveSpawner();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"core-regions.bin"))))){
            while(in.available()>0)check(in);
        }
        if(errors!=0)throw new AssertionError("placements "+errors+" allowed="+accepted+" "+failures);
        System.out.println("OK core regions build="+Version.buildString()+" cases="+count+" allowed="+accepted);
    }
}
