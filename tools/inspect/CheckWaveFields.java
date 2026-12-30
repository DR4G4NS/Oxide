import arc.struct.IntSeq;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.Items;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.Groups;
import mindustry.world.Tile;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Ask the original field for its target cells without running an asynchronous
 * path thread. Match the process-local field identity for the no-wave case. */
public final class CheckWaveFields {
    static class Sources extends Pathfinder.EnemyCoreField {
        @Override public int hashCode(){return team.id*4;}
        int[] inspect(Team side){
            team=side;
            var cells=new IntSeq();
            getPositions(cells);
            var out=cells.toArray();
            Arrays.sort(out);
            return out;
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckPathfinder.init(40,40);
        int cells=0,samples=0,diversions=0,errors=0;
        int[] misses=new int[4];
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"wave-fields.bin"))))){
            for(int layout=0;layout<5;layout++){
                Groups.clear();
                Vars.state=new GameState();
                Vars.indexer=new BlockIndexer();
                for(int y=0;y<40;y++)for(int x=0;x<40;x++)
                    Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
                for(int i=in.readUnsignedByte();i>0;i--){
                    var t=Vars.world.tile(in.readInt());
                    var block=Vars.content.block(in.readShort());
                    var team=Team.get(in.readUnsignedByte());
                    int mode=in.readUnsignedByte();
                    t.setBlock(block,team,0);
                    if(t.build instanceof CoreBuild core)Vars.state.teams.registerCore(core);
                    t.build.efficiency=0;
                    switch(mode){
                        case 0 -> t.build.enabled=false;
                        case 1 -> t.build.items.set(Items.copper,1);
                        case 3 -> t.build.power.status=.5f;
                    }
                    Vars.indexer.addIndex(t);
                }
                var r=Vars.state.rules;
                for(int capture=0;capture<2;capture++)for(int kind=0;kind<4;kind++){
                    var side=Team.get(kind==2?5:2);
                    r.waveTeam=Team.crux;
                    r.waves=kind!=3;
                    r.randomWaveAI=kind!=0;
                    r.coreCapture=capture!=0;
                    Vars.state.teams.updateTeamStats();
                    var field=new Sources();
                    for(int wave=1;wave<=64;wave++){
                        Vars.state.wave=wave;
                        Vars.state.tick=(wave-1)*5400. + (wave%2==0 ? 5399.999999 : 0.);
                        arc.util.Time.setInternalTime(3. * wave);
                        var expected=field.inspect(side);
                        int[] rust=new int[in.readUnsignedByte()];
                        for(int j=0;j<rust.length;j++)rust[j]=in.readInt();
                        samples++;
                        cells+=expected.length;
                        if(expected.length>2+capture)diversions++;
                        if(!Arrays.equals(rust,expected)){
                            errors++;
                            if(misses[kind]++<3)System.err.println("layout="+layout+" capture="+capture+
                                " mode="+kind+" wave="+wave+" Rust="+Arrays.toString(rust)+" JAR="+Arrays.toString(expected));
                        }
                    }
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing wave field records");
        }
        CheckCoreChoices.run(args[0]);
        System.out.println("OK wave fields build="+Version.buildString()+" fields="+samples+" cells="+cells+
            " diversions="+diversions+" differences="+Arrays.toString(misses));
        if(errors!=0)throw new AssertionError(errors+" different wave fields");
    }
}
