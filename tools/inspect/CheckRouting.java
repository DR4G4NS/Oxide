import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.world.blocks.distribution.Router.RouterBuild;
import mindustry.world.blocks.distribution.Sorter.SorterBuild;

/** Ordered placement gives routers the same sequence of surrounding buildings. */
public final class CheckRouting {
    static final int[][] small={{1,0},{0,1},{-1,0},{0,-1}};
    static final int[][] large={{2,0},{2,1},{1,2},{0,2},{-1,1},{-1,0},{0,-1},{1,-1}};

    static Building place(int block,int dx,int dy){
        var tile=Vars.world.tile(16+dx,16+dy);
        tile.setBlock(Vars.content.block(block),Team.sharded,0);
        tile.build.updateProximity();
        return tile.build;
    }

    static void run(DataInputStream in,int id,boolean manual) throws Exception {
        Vars.world.resize(32,32).fill();
        var center=place(id,0,0);
        if(center instanceof SorterBuild sorter)sorter.sortItem=Vars.content.item(1);
        var coords=id==267 ? large:small;
        var ports=new RouterBuild[coords.length];
        for(int i=0;i<coords.length;i++){
            ports[i]=(RouterBuild)place(266,coords[i][0],coords[i][1]);
            if(center.proximity.get(i)!=ports[i])throw new AssertionError("proximity "+id+" "+i);
        }
        var pilot=mindustry.gen.Player.create();
        if(manual){
            pilot.team(Team.sharded);
            pilot.unit(((RouterBuild)center).unit());
        }
        for(int tick=1;tick<=960;tick++){
            if(manual){
                pilot.unit().aimX=tick*71%257;
                pilot.unit().aimY=tick*53%257;
                pilot.unit().isShooting=tick%51>=8;
            }
            Time.time=tick+240;
            Time.setInternalTime(Time.time);
            var item=Vars.content.item(tick/7%3);
            int mask=in.readUnsignedByte();
            var source=ports[in.readUnsignedByte()];
            center.enabled=in.readBoolean();
            boolean accepted=in.readBoolean();
            int chosen=in.readUnsignedByte();
            for(int i=0;i<ports.length;i++){
                var q=ports[i];
                if(q.items.any())q.removeStack(q.items.first(),1);
                if((mask & (1<<i))==0)q.handleItem(center,Vars.content.item(20));
            }
            boolean ok=center.acceptItem(source,item);
            if(ok!=accepted)throw new AssertionError("acceptance "+id+" tick "+tick);
            if(ok)center.handleItem(source,item);
            center.update();
            int sent=255;
            for(int i=0;i<ports.length;i++){
                if(ports[i].items.any() && ports[i].items.first().id<3){
                    if(sent!=255)throw new AssertionError("duplicate output");
                    sent=i;
                }
            }
            if(sent!=chosen)throw new AssertionError("target "+id+" tick "+tick+" Oxide="+chosen+" JAR="+sent);
            var rust=in.readNBytes(in.readInt());
            var out=new ByteArrayOutputStream();
            center.writeSync(Writes.get(new DataOutputStream(out)));
            var jar=out.toByteArray();
            var hex=HexFormat.of();
            if(!Arrays.equals(rust,jar))throw new AssertionError("body "+id+" tick "+tick+" Oxide="+hex.formatHex(rust)+" JAR="+hex.formatHex(jar));
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"routing.bin"))))){
            for(int id=264;id<=269;id++)run(in,id,false);
            for(int id=266;id<=267;id++)run(in,id,true);
            if(in.read()!=-1)throw new AssertionError("trailing fixture");
        }
        System.out.println("OK routing build="+Version.buildString()+" ticks=7680 snapshots=64 manual=1920");
    }
}
