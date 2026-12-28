import arc.Core;
import java.io.*;
import java.util.zip.InflaterInputStream;
import mindustry.net.NetworkIO;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Items;
import mindustry.core.*;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;
import mindustry.world.blocks.logic.MessageBlock.MessageBuild;
import static mindustry.Vars.world;

/** Inspect complete saved worlds, including former multiblock proxies,
 * payload-independent construction progress and packed terrain data. */
public final class CheckMapEdits {
    static int loads,cells;
    static void require(boolean good,String message){
        if(!good)throw new AssertionError("load "+loads+" "+message);
    }
    static void check(){
        loads++;
        require(world.width()==32 && world.height()==32,"dimensions");
        for(int y=0;y<32;y++)for(int x=0;x<32;x++){
            var tile=world.tile(x,y);
            String label=x+","+y;
            boolean colored=y==2 && x>=3 && x<=6;
            String floor=colored?"colored-floor":x==4 && y==27?"ice":"stone";
            String overlay=colored?"character-overlay":x==4 && y==26?"ore-lead":"air";
            require(tile.floor().name.equals(floor),label+" floor "+tile.floor());
            require(tile.overlay().name.equals(overlay),label+" overlay "+tile.overlay());
            if(colored){
                int n=x-3;
                require((tile.data&255)==0x91+n && (tile.floorData&255)==0x81 &&
                        (tile.overlayData&255)==0x7f && tile.extraData==0x12345678+n,label+" packed data "+
                        tile.data+"/"+tile.floorData+"/"+tile.overlayData+"/"+tile.extraData);
            }
            String block="air";
            int cx=-1,cy=-1;
            if(y==2 && x==4)block="colored-wall";
            if(y==25 && x==9)block="stone-wall";
            if((x==5 && y==2) || (x==14 && y==14)){block="conveyor";cx=x;cy=y;}
            if(x>=17 && x<=19 && y>=17 && y<=19){block="vault";cx=18;cy=18;}
            if(x>=25 && x<=26 && y>=25 && y<=26){block="container";cx=25;cy=25;}
            if(x>=24 && x<=25 && y>=10 && y<=11){block="copper-wall-large";cx=24;cy=10;}
            if(x>=23 && x<=24 && y>=16 && y<=17){block="build2";cx=23;cy=16;}
            if(x==21 && y==7){block="message";cx=x;cy=y;}
            require(tile.block().name.equals(block),label+" expected "+block+", got "+tile.block());
            require(cx<0?tile.build==null:tile.build==world.build(cx,cy)&&tile.build!=null,label+" building origin");
            cells++;
        }
        var store=world.build(25,25);
        require(store.health==137f && store.rotation==2 && store.items.total()==43 &&
                store.items.get(Items.copper)==18 && store.items.get(Items.lead)==25,"damaged container");
        require(world.build(18,18).team.id==2 && world.build(24,10).rotation==1,"team and orientation");
        require(world.build(21,7) instanceof MessageBuild b && "Cargo 43 Ω".contentEquals(b.message),"message");
        require(world.build(23,16) instanceof ConstructBuild b && b.current.name.equals("copper-wall-large")
                && b.progress==0.375f && b.rotation==3,"construction progress");
    }
    static int maps,mapCells,centers;
    static void join(Path file)throws IOException{
        join(file,11,77f,913d);
    }
    static void join(Path file,int wave,float countdown,double tick)throws IOException{
        byte[] bytes;
        try(var zipped=new InflaterInputStream(Files.newInputStream(file))){
            bytes=zipped.readAllBytes();
        }
        // NetworkIO closes the provided stream. A byte-array input still
        // exposes the number of unread bytes after that close.
        var input=new ByteArrayInputStream(bytes);
        NetworkIO.loadWorld(input);
        if(input.available()!=0)throw new AssertionError(file+" trailing world bytes");
        require(Vars.player.id==1_000_001 && "Explorer".equals(Vars.player.name),"local player identity");
        require(Vars.state.wave==wave && Vars.state.wavetime==countdown && Vars.state.tick==tick,
            "round clock "+Vars.state.wave+"/"+Vars.state.wavetime+"/"+Vars.state.tick+" expected "+wave+"/"+countdown+"/"+tick);
    }
    static void bundled(Path dir,String name)throws IOException{
        join(dir.resolve("projection-"+name+".net"));
        try(var data=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("projection-"+name+".bin"))))){
            int width=data.readUnsignedShort(),height=data.readUnsignedShort(),expected=data.readInt();
            require(width==world.width()&&height==world.height(),name+" dimensions");
            int count=0;
            for(int y=0;y<height;y++)for(int x=0;x<width;x++){
                var tile=world.tile(x,y);
                int floor=data.readShort(),overlay=data.readShort(),block=data.readShort();
                if(floor!=tile.floorID()||overlay!=tile.overlayID()||block!=tile.blockID()){
                    throw new AssertionError(name+" at "+x+","+y+" Rust="+floor+"/"+overlay+"/"+block+
                        " client="+tile.floorID()+"/"+tile.overlayID()+"/"+tile.blockID());
                }
                if(tile.build!=null&&tile.isCenter())count++;
                mapCells++;
            }
            require(data.read()==-1,name+" trailing cells");
            require(count==expected,name+" expected "+expected+" buildings, got "+count);
            centers+=count;
            maps++;
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        Path dir=Path.of(args[0]);
        CheckWorldSave.setup(dir);
        Vars.netClient=new NetClient();
        Core.files=new arc.mock.MockFiles();
        for(String file:new String[]{"edited.msav","edited-reload.msav"}){
            CheckWorldSave.load(dir.resolve(file));
            check();
        }
        join(dir.resolve("edited.net"));
        check();
        for(String map:new String[]{"maze","archipelago","frontier","frozenForest","groundZero"})bundled(dir,map);
        System.out.println("OK map edits build="+Version.buildString()+" loads="+loads+" cells="+cells+
            " maps="+maps+" mapCells="+mapCells+" centers="+centers);
    }
}
