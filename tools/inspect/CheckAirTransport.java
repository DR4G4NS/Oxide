import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.gen.*;
import mindustry.game.Team;
import mindustry.world.blocks.distribution.*;

/** Track a loaded line segment from the original tile through a
 * detached hold. A stack's link after landing belongs to the new site. */
final class CheckAirTransport {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int block,mode,dir,tick,cases,loaded,links,frames;
    static DataInputStream in;

    static void check(String key,float rust,float value){
        if(Math.abs(rust-value)<0.0001f)return;
        String name=block+" "+key;
        if(errors.merge(name,1,Integer::sum)==1)
            System.err.println(name+" mode="+mode+" d="+dir+" t="+tick+" Rust="+rust+" JAR="+value);
    }

    static void record(Building t)throws Exception{
        int count=in.readInt();
        check("items",count,t.items.total());
        if(t.items.any())loaded++;
        if(t instanceof Conveyor.ConveyorBuild b){
            check("len",count,b.len);
            for(int i=0;i<count;i++){
                int k=b.len-1-i;
                if(k<0){in.skipNBytes(8);continue;}
                check("x",in.readFloat(),b.xs[k]);
                check("y",in.readFloat(),b.ys[k]);
            }
        }else if(t instanceof StackConveyor.StackConveyorBuild b){
            int link=in.readInt();
            check("linkX",link>>16,b.link>>16);
            check("linkY",link&65535,b.link&65535);
            check("cooldown",in.readFloat(),b.cooldown);
            if(tick==33 && b.link!=-1)links++;
        }else{
            // Router has no externally observable clock after it can send.
            float clock=t instanceof Router.RouterBuild b?Math.min(1,b.time)
                :t instanceof Duct.DuctBuild b?b.progress
                :t instanceof OverflowDuct.OverflowDuctBuild b?b.progress
                :((DuctRouter.DuctRouterBuild)t).progress;
            check("progress",in.readFloat(),clock);
        }
        frames++;
    }

    static void trace()throws Exception{
        block=in.readShort();
        dir=in.readUnsignedByte();
        mode=in.readUnsignedByte();
        CheckFieldTurns.ocean();
        Vars.state.rules.unitPayloadUpdate=mode!=0;
        var cell=Vars.world.tile(15,15);
        var landing=Vars.world.tile(25,25);
        for(int x=25;x<=26;x++)for(int y=25;y<=26;y++)
            Vars.world.tile(x,y).setFloor((mindustry.world.blocks.environment.Floor)Blocks.stone);
        cell.setBlock(Vars.content.block(block),Team.sharded,dir);
        var b=cell.build;
        b.enabled=mode!=2;
        var oct=UnitTypes.oct.create(Team.sharded);
        oct.set(b.x,b.y);
        var hold=(Payloadc)oct;
        if(mode==4)hold.addPayload(new mindustry.world.blocks.payloads.BuildPayload(Blocks.powerSource,Team.sharded));
        if(!hold.canPickup(b))throw new AssertionError("pickup "+b);
        if(b instanceof Conveyor.ConveyorBuild)b.handleStack(Items.copper,2,oct);
        else if(b instanceof StackConveyor.StackConveyorBuild stack){
            if(mode!=3)b.handleStack(Items.copper,4,oct);
            stack.cooldown=0.85f;
        }else{
            for(int i=0;i<(block==280?10:1);i++)b.handleItem(b,Items.copper);
        }
        hold.pickup(b);
        if(cell.build!=null)throw new AssertionError("vacancy");
        oct.set(200+b.block.offset,200+b.block.offset);
        for(tick=0;tick<=32;tick++){
            if(tick>0){
                Time.delta=new float[]{1,0.5f,1.25f,2}[tick%4];
                Time.update();
                oct.update();
            }
            record(b);
        }
        oct.set(200+b.block.offset,200+b.block.offset);
        if(!hold.dropLastPayload() || b!=landing.build || b.rotation!=dir)
            throw new AssertionError("drop "+block+" rotation="+b.rotation+" expected="+dir+" at "+b.tile);
        record(b);
        cases++;
    }

    static void run(String dir)throws Exception{
        Vars.emptyTile=new mindustry.world.Tile(32747,32747);
        var path=Path.of(dir,"air-transport-"+Version.buildString()+".bin");
        try(var data=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            in=data;
            while(data.available()>0)trace();
        }
        System.out.println("Air transport layouts="+cases+" ticks="+(32*cases)+" samples="+frames+" loaded="+loaded+" links="+links);
        if(cases!=216 || frames!=7344 || loaded!=7072 || links!=28 || !errors.isEmpty())
            throw new AssertionError("transport coverage "+errors);
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        run(args[0]);
    }
}
