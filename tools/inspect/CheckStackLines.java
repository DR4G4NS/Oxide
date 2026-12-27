import arc.math.geom.Geometry;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.world.blocks.distribution.Router.RouterBuild;
import mindustry.world.blocks.distribution.StackConveyor.StackConveyorBuild;

public final class CheckStackLines {
    private static int bodies, ticks, layouts;

    static void shapes(DataInputStream in)throws IOException {
        for(int id:new int[]{259,279})for(int next:new int[]{259,279})for(int mask=0;mask<625;mask++){
            Vars.world.resize(32,32).fill();
            var t=(StackConveyorBuild)CheckDucts.place(id,0,0,0);
            int m=mask;
            for(int d=0;d<4;d++,m/=5)if(m%5!=0)CheckDucts.place(next,d,1,m%5-1);
            int expected=in.readUnsignedByte();
            if(expected!=t.state)throw new AssertionError("shape "+id+" + "+next+" mask="+mask+" Oxide="+expected+" JAR="+t.state);
            layouts++;
        }
    }

    static Building place(Building base,int id,int dir,int rotation){
        var tile=Vars.world.tile(base.tileX()+Geometry.d4x(dir),base.tileY()+Geometry.d4y(dir));
        tile.setBlock(Vars.content.block(id),Team.sharded,rotation);
        tile.build.updateProximity();
        return tile.build;
    }

    static void line(DataInputStream in,int id,int r,int kind)throws Exception{
        Vars.world.resize(32,32).fill();
        int end=kind==1?(r+1)%4:r;
        var belt=new StackConveyorBuild[new int[]{3,4,3,1}[kind]];
        var head=belt[0]=(StackConveyorBuild)CheckDucts.place(id,0,0,r);
        for(int i=1;i<belt.length;i++){
            int next=(kind==2 && i==1)?538-id:id;
            belt[i]=(StackConveyorBuild)place(belt[i-1],next,i==1?r:end,end);
        }
        var tail=belt[belt.length-1];
        var source=place(head,266,(r+2)%4,0);
        var out=new RouterBuild[3];
        for(int i=0;i<3;i++)out[i]=(RouterBuild)place(tail,266,(end+new int[]{0,1,3}[i])%4,0);
        for(int tick=1;tick<=960;tick++){
            CheckDucts.clock(in);
            float power=in.readFloat();
            var item=Vars.content.item(in.readShort());
            int mask=in.readUnsignedByte(),n=in.readUnsignedByte(),expected=in.readUnsignedByte();
            for(int i=0;i<3;i++)CheckDucts.block(out[i],tail,(mask&(1<<i))!=0);
            int accepted;
            if(n>0){
                accepted=head.acceptStack(item,n,null);
                if(accepted>0)head.handleStack(item,accepted,null);
            }else{
                accepted=head.acceptItem(source,item)?1:0;
                if(accepted>0)head.handleItem(source,item);
            }
            String context=" block="+id+" rotation="+r+" type="+kind+" tick="+tick;
            if(expected!=accepted)throw new AssertionError("admission"+context+" Oxide="+expected+" JAR="+accepted);
            for(var t:belt){
                t.enabled=in.readBoolean();
                if(in.readBoolean())t.applyBoost(1.5f,2f);
                if(t.power!=null)t.power.status=power;
                t.update();
            }
            for(int i=0;i<3;i++){
                int value=out[i].items.any()?out[i].items.first().id:-1;
                int stored=in.readShort();
                if(value!=stored)throw new AssertionError("output "+i+context+" Oxide="+stored+" JAR="+value);
            }
            for(var t:belt){
                int role=in.readUnsignedByte();
                if(role!=t.state)throw new AssertionError("role"+context+" Oxide="+role+" JAR="+t.state);
                CheckDucts.check(in,t,tick);
                bodies++;
            }
            ticks++;
        }
    }

    public static void main(String[] args)throws Exception {
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"stack-lines.bin"))))){
            shapes(in);
            for(int id:new int[]{259,279})for(int r=0;r<4;r++)for(int kind=0;kind<4;kind++)line(in,id,r,kind);
            if(in.read()!=-1)throw new AssertionError("trailing stack data");
        }
        System.out.println("OK stack lines build="+Version.buildString()+" layouts="+layouts+" ticks="+ticks+" bodies="+bodies);
    }
}
