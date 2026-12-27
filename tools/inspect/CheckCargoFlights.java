import arc.Core;
import arc.math.Mathf;
import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.ai.types.CargoAI;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.net.Packet;
import mindustry.world.Tile;
import mindustry.world.blocks.units.UnitCargoLoader.UnitTransportSourceBuild;
import mindustry.world.blocks.units.UnitCargoUnloadPoint.UnitCargoUnloadPointBuild;

/** Replay Manifold flights with a real CargoAI, live block flags and generated calls. */
public final class CheckCargoFlights {
    static int scenario, tick, ticks, loads, drops, bodies, stale, stored, errors;
    static DataInputStream input;
    static Set<String> reported=new HashSet<>();
    static void fail(String field,String why){
        errors++;
        if(reported.add(scenario+"/"+field) && reported.size()<=45)
            System.err.println("flight "+scenario+" t="+tick+" "+field+" "+why);
    }
    static void check(String field,float jar,float oxide) {
        if(jar!=oxide)fail(field,"jar="+jar+" oxide="+oxide);
    }
    static void blob(String field,byte[] expected)throws IOException{
        int n=input.readUnsignedShort();
        byte[] raw=new byte[n];
        input.readFully(raw);
        int i=Arrays.mismatch(expected,raw);
        if(i>=0)fail(field,"byte "+i+" jar="+HexFormat.of().formatHex(expected)+" oxide="+HexFormat.of().formatHex(raw));
    }
    static void packet(Packet p)throws IOException {
        var stream=new ByteArrayOutputStream();
        if(p!=null){
            stream.write(Net.getPacketId(p));
            p.write(new Writes(new DataOutputStream(stream)));
        }
        blob("packet",stream.toByteArray());
    }
    static Building place(int p,int block,Team team){
        var t=Vars.world.tile(p);
        t.setBlock(Vars.content.block(block),team,0);
        Vars.indexer.addIndex(t);
        return t.build;
    }
    static void trace()throws IOException{
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.state.rules.unitCap=8;
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        int id=input.readInt();
        var team=Team.get(input.readUnsignedByte());
        var home=(UnitTransportSourceBuild)place((12<<16)|12,281,team);
        var pads=new UnitCargoUnloadPointBuild[3];
        var buildings=new ArrayList<Building>();
        var stores=new ArrayList<Building>();
        buildings.add(home);
        for(int i=0;i<3;i++){
            int pos=input.readInt();
            var pad=(UnitCargoUnloadPointBuild)place(pos,282,Team.get(input.readUnsignedByte()));
            pads[i]=pad;
            buildings.add(pad);
            pad.item=Vars.content.item(input.readShort());
            int n=input.readInt();
            if(n>0)pad.items.add(pad.item,n);
            if(input.readBoolean()){
                var store=place(pos+(2<<16),345,pad.team);
                pad.proximity.addUnique(store);
                stores.add(store);
            }
        }
        buildings.addAll(stores);
        Time.time=60;
        Time.delta=1;
        var u=Vars.content.unit(62).create(team);
        u.id=id;
        u.set(home.x,home.y);
        u.rotation=90;
        home.unit=u;
        ((BuildingTetherc)u).building(home);
        Mathf.rand.setSeed(id);
        var ai=new CargoAI();
        u.controller(ai);
        u.add();
        u.updateLastPosition();
        for(tick=0;tick<1440;tick++){
            Time.delta=input.readFloat();
            Time.time+=Time.delta;
            home.items.add(Vars.content.item(1),input.readInt());
            home.items.add(Vars.content.item(4),input.readInt());
            int change=input.readShort();
            if(change!=-2)pads[0].item=Vars.content.item(change);
            if(input.readBoolean())pads[1].items.clear();
            int amount=u.stack.amount;
            var old=ai.unloadTarget;
            int onPad=old==null?0:old.items.total();
            u.updateLastPosition();
            u.update();
            Packet message=null;
            if(u.stack.amount>amount){
                loads++;
                var p=new TakeItemsCallPacket();
                p.build=home;p.item=u.stack.item;p.amount=u.stack.amount-amount;p.to=u;
                message=p;
            }else if(old!=null && old.items.total()>onPad){
                drops++;
                var p=new TransferItemToCallPacket();
                p.build=old;p.item=u.stack.item;p.amount=old.items.total()-onPad;p.unit=u;p.x=u.x;p.y=u.y;
                message=p;
            }
            for(var pad:pads)pad.update();
            check("x",u.x,input.readFloat());
            check("y",u.y,input.readFloat());
            check("vx",u.vel.x,input.readFloat());
            check("vy",u.vel.y,input.readFloat());
            check("angle",u.rotation,input.readFloat());
            check("item",u.stack.item.id,input.readShort());
            check("amount",u.stack.amount,input.readInt());
            for(var b:buildings){
                for(int item:new int[]{1,4})
                    check(b.pos()+" item "+item,b.items.get(Vars.content.item(item)),input.readInt());
                if(b instanceof UnitCargoUnloadPointBuild pad){
                    if(pad.stale)stale++;
                    if(pad.stale!=input.readBoolean())fail("stale","pad="+b.pos());
                    check("cooldown",pad.staleTimer,input.readFloat());
                }
            }
            packet(message);
            if(tick%90==0){
                var buf=new ByteArrayOutputStream();
                var write=new Writes(new DataOutputStream(buf));
                u.writeSync(write);
                blob("sync",buf.toByteArray());
                buf.reset();
                u.write(write);
                blob("native",buf.toByteArray());
                for(var pad:pads){
                    buf.reset();
                    pad.writeAll(write);
                    blob("pad",buf.toByteArray());
                }
                bodies+=5;
            }
            ticks++;
        }
        for(var store:stores)stored+=store.items.total();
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
                Path.of(args[0],"flights-cargo.bin"))))){
            input=in;
            for(scenario=0;scenario<16;scenario++)trace();
            if(in.read()!=-1 || errors!=0)throw new AssertionError("flight mismatches="+errors);
        }
        System.out.printf("OK cargo flights build=%s cases=%d ticks=%d bodies=%d loads=%d drops=%d stale=%d stored=%d%n",
            Version.buildString(),scenario,ticks,bodies,loads,drops,stale,stored);
    }
}
