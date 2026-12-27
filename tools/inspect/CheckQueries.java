import arc.math.geom.QuadTree;
import arc.math.geom.Rect;
import arc.struct.Seq;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;

/** Execute the Rust programs with the real parser and team indexes.
 * Compare complete ordered query results and filtered fetches. */
public final class CheckQueries {
    static final Unit[] units=new Unit[100];
    static int queries, fetches, hits, mismatches;

    static void spawn(DataInputStream in)throws Exception{
        for(int i=0;i<64;i++){
            var tile=Vars.world.tile(in.readInt());
            var block=Vars.content.block(in.readShort());
            var team=Team.get(in.readUnsignedByte());
            tile.setBlock(block,team,0);
            var data=team.data();
            if(data.buildingTree==null)data.buildingTree=new QuadTree<>(new Rect(0,0,Vars.world.unitWidth(),Vars.world.unitHeight()));
            if(!data.buildings.contains(tile.build,true)){
                data.buildingTree.insert(tile.build);
                data.buildings.add(tile.build);
                data.getBuildings(block).add(tile.build);
            }
        }
        for(int i=0;i<units.length;i++){
            int id=in.readInt();
            var type=Vars.content.unit(in.readShort());
            var u=units[i]=type.create(Team.get(in.readUnsignedByte()));
            u.id=id;
            u.add();
        }
    }

    static void skipLayout(DataInputStream in)throws Exception{
        for(int i=0;i<64;i++){
            var tile=Vars.world.tile(in.readInt());
            if(tile.block().id!=in.readShort() || tile.team().id!=in.readUnsignedByte())throw new AssertionError("tile "+i);
        }
        for(var u:units){
            if(u.id!=in.readInt() || u.type.id!=in.readShort() || u.team.id!=in.readUnsignedByte())throw new AssertionError("unit "+u);
        }
    }

    static LExecutor run(String code)throws Exception{
        var exec=new LExecutor();
        exec.privileged=true;
        exec.team=Team.sharded;
        exec.load(LAssembler.assemble(code,true));
        for(int i=0;i<exec.instructions.length;i++)exec.runOnce();
        return exec;
    }
    static String read(DataInputStream in)throws IOException{
        return in.readUnsignedByte()+"/"+in.readInt();
    }
    static String ref(Object obj){
        if(obj==null)return "0/-1";
        if(obj instanceof Unit u)return "1/"+u.id;
        if(obj instanceof Building b)return "2/"+b.pos();
        throw new AssertionError("unexpected object "+obj);
    }
    static void mismatch(String msg){
        if(++mismatches<=12)System.err.println(msg);
    }
    static void query(DataInputStream in)throws Exception{
        var code=in.readUTF();
        var exec=run(code);
        if(!(exec.queryResult.obj() instanceof Seq<?> list))throw new AssertionError("no list "+code);
        if(exec.optionalVar("alias").obj()!=list || exec.optionalVar("count").num()!=list.size
            || exec.optionalVar("length").num()!=list.size || exec.optionalVar("head").obj()!=(list.isEmpty()?null:list.first())
            || exec.optionalVar("missing").obj()!=null || exec.optionalVar("negative").obj()!=null)
            throw new AssertionError("result access "+code);
        int count=in.readUnsignedShort();
        var actual=new ArrayList<String>();
        var rust=new ArrayList<String>();
        for(int i=0;i<count;i++)rust.add(read(in));
        for(var obj:list)actual.add(ref(obj));
        if(!rust.equals(actual))mismatch(code.split("\n")[2]+" Rust="+rust+" Java="+actual);
        queries++;
        hits+=list.size;
    }
    static void fetch(DataInputStream in)throws Exception{
        var code=in.readUTF();
        var exec=run(code);
        var obj=exec.optionalVar("out");
        var num=exec.optionalVar("n");
        String expected=read(in);
        int count=in.readInt();
        if(!obj.isobj || num.isobj || !ref(obj.obj()).equals(expected) || num.num()!=count){
            mismatch(code.split("\n")[0]+" Rust="+expected+" "+count+" Java="+ref(obj.obj())+" "+num.num());
        }
        fetches++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        arc.Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        Groups.resize(-250,-250,756,756);
        Vars.state.rules.waves=false;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"region-query.bin"))))){
            spawn(in);
            for(int pass=0;pass<3;pass++){
                for(var unit:units)unit.set(in.readFloat(),in.readFloat());
                Vars.state.teams.updateTeamStats();
                for(int i=0;i<336;i++)query(in);
            }
            if(in.read()!=-1)throw new AssertionError("trailing query");
        }
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"team-fetch.bin"))))){
            skipLayout(in);
            for(int i=0;i<720;i++)fetch(in);
            if(in.read()!=-1)throw new AssertionError("trailing fetch");
        }
        if(mismatches!=0)throw new AssertionError("differences="+mismatches+" hits="+hits);
        System.out.println("OK queries build="+Version.buildString()+" queries="+queries+" hits="+hits+" fetches="+fetches);
    }
}
