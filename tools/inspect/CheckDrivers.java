import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.gen.Groups;
import mindustry.world.blocks.distribution.MassDriver.MassDriverBuild;
import mindustry.world.blocks.distribution.Router.RouterBuild;

/** Exercise Building updates, actual mass driver bolts and scheduled queue releases. */
public final class CheckDrivers {
    static int bodies,ticks,shots;
    static Building place(int p,int id){
        var tile=Vars.world.tile(p);
        tile.setBlock(Vars.content.block(id),Team.sharded,0);
        tile.build.updateProximity();
        return tile.build;
    }

    static void run(DataInputStream in,int mode)throws Exception {
        Groups.isClearing=true;
        Groups.bullet.clear();
        Groups.isClearing=false;
        Vars.world.resize(32,32).fill();
        var drivers=new MassDriverBuild[in.readUnsignedByte()];
        for(int i=0;i<drivers.length;i++)drivers[i]=(MassDriverBuild)place(in.readInt(),271);
        var port=(RouterBuild)place(in.readInt(),266);
        Time.clear();Time.time=240;Time.setInternalTime(240);
        int total=0,delivered=0;
        for(int tick=1;tick<=1440;tick++){
            Time.delta=in.readFloat();
            Time.update();
            CheckDucts.block(port,drivers[0],!in.readBoolean());
            int previous=Groups.bullet.size();
            for(var t:drivers){
                t.link=in.readInt();
                t.power.status=in.readFloat();
                t.enabled=in.readBoolean();
                if(in.readBoolean())t.applyBoost(1.5f,2f);
                var item=Vars.content.item(in.readShort());
                int n=in.readInt();
                if(n>0)t.items.add(item,n);
                total+=n;
            }
            for(var t:drivers)t.update();
            shots+=Groups.bullet.size()-previous;
            Groups.bullet.updatePhysics();
            Groups.bullet.update();
            String key=" case="+mode+" tick="+tick;
            int sent=in.readShort(),actual=port.items.any()?port.items.first().id:-1;
            if(sent!=actual)throw new AssertionError("output"+key+" Oxide="+sent+" JAR="+actual);
            for(var t:drivers){
                String context=key+" position="+t.pos();
                CheckTerrain.equal("reload"+context,in.readFloat(),t.reloadCounter);
                int count=in.readUnsignedByte();
                if(count!=t.waitingShooters.size)throw new AssertionError("queue"+context+" Oxide="+count+" JAR="+t.waitingShooters.size);
                for(var b:t.waitingShooters)if(b.pos()!=in.readInt())throw new AssertionError("order"+context);
                CheckDucts.check(in,t,tick);
                bodies++;
            }
            if(actual>=0 && actual<20)delivered++;
            int inventory=0;
            for(var t:drivers)inventory+=t.items.total();
            for(var bullet:Groups.bullet){
                var data=(mindustry.world.blocks.distribution.MassDriver.DriverBulletData)bullet.data;
                for(int amount:data.items)inventory+=amount;
            }
            int diff=total-delivered-inventory,loss=in.readInt();
            if(diff!=loss)throw new AssertionError("loss"+key+" Oxide="+loss+" JAR="+diff);
            ticks++;
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"drivers.bin"))))){
            for(int mode=0;mode<3;mode++)run(in,mode);
            if(in.read()!=-1)throw new AssertionError("trailing driver data");
        }
        CheckDriverCombat.run(Path.of(args[0]));
        System.out.println("OK mass drivers build="+Version.buildString()+" ticks="+ticks+" bodies="+bodies+" shots="+shots);
    }
}
