import arc.Core;
import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.entities.units.AIController;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.io.JsonIO;
import mindustry.logic.*;
import mindustry.world.Tile;

/** Compare privileged instructions, generated client RPCs and full Unit updates. */
public final class CheckMapArea {
    static final int[][] blocks={
        {4,4,266,1}, {8,9,266,1}, {20,18,257,1}, {21,18,257,2},
        {12,12,325,2}, {25,25,431,1}, {3,21,446,1}, {21,6,443,1},
        {9,8,257,0}, {2,2,266,2}
    };
    static int cases,steps,packets,states,motions,errors;
    static String label;
    static java.lang.reflect.Method noChange;
    static String string(DataInputStream in)throws IOException{
        if(!in.readBoolean())throw new IOException("missing string");
        return in.readUTF();
    }
    static void check(boolean condition,String message){
        if(!condition&&++errors<=15)System.err.println(label+" "+message);
    }
    static String bounds(Rules rules) {
        return rules.limitMapArea+" "+rules.limitX+" "+rules.limitY+" "+rules.limitWidth+" "+
            rules.limitHeight+" "+rules.disableOutsideArea;
    }
    static void movement(DataInputStream data)throws IOException {
        for(Team team:new Team[]{Team.sharded,Team.crux})for(int type:new int[]{0,15}){
            for(float dt:new float[]{0.5f,1f,2f})for(float[] start:new float[][]{{20,37},{129,117},{222,235}}){
                var u=Vars.content.unit(type).create(team);
                u.set(start[0],start[1]);
                u.controller(new AIController(){ @Override public void updateUnit(){} });
                Time.delta=dt;
                u.add();
                u.update();
                float[] rust={data.readFloat(),data.readFloat(),data.readFloat(),data.readFloat()};
                float[] actual={u.x,u.y,u.vel.x,u.vel.y};
                check(Arrays.equals(rust,actual),team+" "+u.type+" dt="+dt+" from="+Arrays.toString(start)+
                    " Rust="+Arrays.toString(rust)+" JAR="+Arrays.toString(actual));
                u.remove();
                motions++;
            }
        }
        Time.delta=1f;
    }
    static void test(DataInputStream data)throws Exception {
        Groups.clear();
        Vars.state=new GameState();
        Vars.world.resize(32,32).fill();
        for(int x=0;x<32;x++)for(int y=0;y<32;y++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var rules=JsonIO.read(Rules.class,string(data));
        rules.unitCap=1000;
        Vars.state.rules=rules;
        var buildings=new Building[blocks.length];
        for(int i=0;i<blocks.length;i++){
            var row=blocks[i];
            var team=Team.get(row[3]);
            var tile=Vars.world.tile(row[0],row[1]);
            tile.setBlock(Vars.content.block(row[2]),team);
            buildings[i]=tile.build;
            Vars.state.teams.present.addUnique(team.data());
            team.data().buildings.addUnique(tile.build);
        }
        cases++;
        for(int i=0;i<14;i++){
            if(i==0)for(int k:new int[]{2,5,6})buildings[k].enabled=false;
            if(i==3)buildings[1].enabled=false;
            String script=string(data);
            label="case="+cases+" step="+i+" '"+script+"'";
            String[] operands=script.split(" ");
            int[] args=Arrays.stream(operands,3,7).mapToInt(Integer::parseInt).toArray();
            boolean same=(boolean)noChange.invoke(null,args[0],args[1],args[2],args[3],false);
            LExecutor.runLogicScript(script);
            int count=data.readUnsignedByte();
            check(count==(same?0:1),"unexpected RPC count "+count);
            for(int n=0;n<count;n++){
                if(data.readUnsignedByte()!=121)throw new IOException("wrong RPC ID");
                var frame=new DataInputStream(new ByteArrayInputStream(data.readNBytes(16)));
                var call=new SetMapAreaCallPacket();
                call.read(Reads.get(frame),16);
                call.handled();
                check(frame.available()==0&&Arrays.equals(args,new int[]{call.x,call.y,call.w,call.h}),"wrong RPC payload");
                packets++;
            }
            var rejoined=JsonIO.read(Rules.class,string(data));
            check(bounds(rejoined).equals(bounds(rules)),"Rust="+bounds(rejoined)+" JAR="+bounds(rules));
            for(int k=0;k<buildings.length;k++){
                check(data.readBoolean()==buildings[k].enabled,"building "+k+" JAR="+buildings[k].enabled);
                states++;
            }
            movement(data);
            steps++;
        }
    }
    public static void main(String[] args)throws Exception {
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        noChange=LExecutor.class.getDeclaredMethod("checkMapArea",int.class,int.class,int.class,int.class,boolean.class);
        noChange.setAccessible(true);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"area.bin"))))){
            for(int i=0;i<8;i++)test(in);
            if(in.read()!=-1)throw new IOException("extra map area data");
        }
        if(errors>0)throw new AssertionError(errors+" mismatches");
        System.out.println("OK map area build="+Version.buildString()+" cases="+cases+" steps="+steps+
            " packets="+packets+" buildings="+states+" motions="+motions);
    }
}
