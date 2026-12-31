import arc.Core;
import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.ai.types.CargoAI;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Packet;
import mindustry.world.Tile;
import mindustry.world.blocks.units.UnitCargoLoader.UnitTransportSourceBuild;
import mindustry.world.blocks.units.UnitCargoUnloadPoint.UnitCargoUnloadPointBuild;

/** The final free slots on a shared pad go to the first live units. */
public final class CheckCargoOrder {
    static int loads,deliveries,received;

    static void trial(DataInputStream in)throws IOException{
        Groups.clear();
        Time.clear();
        Time.time=60;
        Time.setInternalTime(60);
        Vars.state=new GameState();
        Vars.state.rules.unitCap=8;
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var team=Team.get(in.readUnsignedByte());
        int space=in.readInt();
        var item=Vars.content.item(1);
        var pad=(UnitCargoUnloadPointBuild)CheckCargoFlights.place(15<<16|15,282,team);
        pad.item=item;
        pad.items.add(item,100-space);
        var ships=new Unit[3];
        var homes=new UnitTransportSourceBuild[3];
        for(int n=0;n<3;n++){
            int i=in.readUnsignedByte();
            var home=homes[i]=(UnitTransportSourceBuild)CheckCargoFlights.place(in.readInt(),281,team);
            var u=ships[i]=Vars.content.unit(62).create(team);
            u.id=in.readInt();
            u.set(home.x,home.y);
            u.rotation=90;
            home.unit=u;
            home.items.add(item,in.readInt());
            ((BuildingTetherc)u).building(home);
            Mathf.rand.setSeed(u.id);
            u.controller(new CargoAI());
            u.add();
            u.updateLastPosition();
        }
        for(int step=0;step<2;step++){
            Time.delta=1;
            Time.time=240+step;
            Time.setInternalTime(Time.time);
            Vars.state.tick=Time.time;
            Vars.state.updateId++;
            CheckCargoFlights.tick=step;
            int[] before=new int[3];
            for(int i=0;i<3;i++){
                var u=ships[i];
                before[i]=u.stack.amount;
                if(step==1){
                    u.set(114+10*i,124);
                    u.vel.setZero();
                }
                u.updateLastPosition();
            }
            Groups.unit.update();
            var packets=new ArrayList<Packet>();
            for(var u:Groups.unit){
                int index=Arrays.asList(ships).indexOf(u);
                int diff=u.stack.amount-before[index];
                if(diff>0){
                    var take=new TakeItemsCallPacket();
                    take.build=homes[index];take.to=u;take.item=item;take.amount=diff;
                    packets.add(take);
                    loads++;
                }else if(diff<0){
                    var drop=new TransferItemToCallPacket();
                    drop.build=pad;drop.unit=u;drop.x=u.x;drop.y=u.y;drop.item=item;drop.amount=-diff;
                    packets.add(drop);
                    deliveries++;
                }
            }
            for(var u:ships)CheckCargoFlights.check("remaining "+u.id,u.stack.amount,in.readInt());
            CheckCargoFlights.check("storage",pad.items.total(),in.readInt());
            if(step==1)received+=pad.items.total()-100+space;
            int count=in.readUnsignedByte();
            CheckCargoFlights.check("packet count",packets.size(),count);
            for(int i=0;i<count;i++)CheckCargoFlights.packet(i<packets.size()?packets.get(i):null);
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckPathfinder.init(40,40);
        Vars.collisions=new mindustry.entities.EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Core.audio=new arc.mock.MockAudio();
        Core.graphics=new arc.mock.MockGraphics();
        Core.camera=new arc.graphics.Camera();
        Groups.resize(-250,-250,1000,1000);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(
                Path.of(args[0],"cargo-order.bin"))))){
            CheckCargoFlights.input=in;
            for(int i=0;i<48;i++){
                CheckCargoFlights.scenario=i;
                trial(in);
            }
            if(in.read()!=-1||CheckCargoFlights.errors!=0)throw new AssertionError("order mismatches="+CheckCargoFlights.errors);
        }
        System.out.println("OK cargo order build="+Version.buildString()+" cases=48 loads="+loads+
            " deliveries="+deliveries+" received="+received);
    }
}
