import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.ArrayList;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.maps.SectorDamage;
import mindustry.world.Tile;

/** Replay loss in the engine, including the order of rebuild plans and
 * damage to buildings that were outside the path to the final core. */
public final class CheckSectorDamage {
    static int layout, sites, plans, damaged;
    static void same(String field,int expected,int actual) {
        if(expected!=actual) throw new AssertionError("layout="+layout+" "+field+" Rust="+expected+" JAR="+actual);
    }
    static void scenario(DataInputStream in) throws Exception {
        Groups.clear();
        Groups.updatePooling();
        Time.clear();
        Vars.state=new GameState();
        Vars.state.rules.sector=Planets.serpulo.sectors.get(170);
        Vars.state.rules.waves=false;
        Vars.indexer=new mindustry.ai.BlockIndexer();
        Vars.world.setGenerating(true);
        for(int y=0;y<40;y++)for(int x=0;x<40;x++){
            int block=in.readUnsignedByte(),floor=in.readUnsignedByte(),overlay=in.readUnsignedByte();
            Vars.world.tiles.set(x,y,new Tile(x,y,floor,overlay,block));
        }
        Vars.world.setGenerating(false);
        var buildings=new ArrayList<Building>();
        var initial=new ArrayList<Float>();
        while(true){
            int pos=in.readInt();
            if(pos==-1)break;
            var tile=Vars.world.tile(pos);
            var block=Vars.content.block(in.readShort());
            var team=Team.get(in.readUnsignedByte());
            tile.setBlock(block,team,0);
            tile.build.health=in.readFloat();
            buildings.add(tile.build);
            initial.add(tile.build.health);
        }
        sites+=buildings.size();
        Vars.state.teams.updateTeamStats();
        Vars.state.set(GameState.State.playing);
        if(Team.sharded.core()==null)throw new AssertionError("missing initial core");
        SectorDamage.apply(1f);
        var queue=Team.sharded.data().plans;
        same("plans",in.readInt(),queue.size);
        for(int i=0;i<queue.size;i++){
            var plan=queue.get(i);
            same("plan "+i,in.readInt(),(plan.x<<16)|(plan.y&65535));
        }
        plans+=queue.size;
        for(int i=0;i<buildings.size();i++){
            var b=buildings.get(i);
            float hp=b.tile.build==b?b.health:-1f;
            if(hp>=0f && hp<initial.get(i))damaged++;
            same("health "+b.block+" @"+b.tile.x+","+b.tile.y, in.readInt(),Float.floatToIntBits(hp));
        }
    }
    public static void main(String[] args) throws Exception {
        var folder=Path.of(args[0]);
        mindustry.graphics.CacheLayer.init();
        CheckRoundState.init(folder);
        arc.Core.settings.setJson(mindustry.io.JsonIO.json);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(folder.resolve("ruins.bin"))))){
            for(var block:Vars.content.blocks())same("static "+block,in.readUnsignedByte(),block.isStatic()?1:0);
            for(layout=0;layout<32;layout++)scenario(in);
            if(in.read()!=-1)throw new AssertionError("unread ruins");
        }
        System.out.println("OK sector damage build="+Version.buildString()+" layouts="+layout+" sites="+sites+
            " plans="+plans+" damaged="+damaged);
    }
}
