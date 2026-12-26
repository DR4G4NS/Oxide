import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.payloads.*;
import mindustry.world.blocks.payloads.PayloadBlock.PayloadBlockBuild;
import mindustry.world.blocks.payloads.PayloadConveyor.PayloadConveyorBuild;

/** Ground contact, entry vectors and velocity impulses from live payloads. */
public final class CheckPayloadMotion{
    static int impulses, entries, rides;
    static Unit make(int type,float x,float y,float height){
        Unit u=Vars.content.unit(type).create(Team.crux);
        u.set(x,y);
        u.rotation=135;
        u.elevation=height;
        Groups.unit.add(u);
        Groups.unit.tree().insert(u);
        return u;
    }
    static void clear(){
        Groups.unit.clear();
        Groups.unit.tree().clear();
    }
    static void vel(DataInputStream in,Unit u,String key)throws IOException{
        CheckTerrain.equal(key+" vx",in.readFloat(),u.vel.x);
        CheckTerrain.equal(key+" vy",in.readFloat(),u.vel.y);
    }
    static void push(DataInputStream in)throws IOException{
        var units=new Unit[360];
        for(int k=0;k<5;k++){
            int kind=in.readUnsignedByte(),id=in.readShort();
            Payload item=kind==1?new BuildPayload(Vars.content.block(id),Team.sharded):
                new UnitPayload(Vars.content.unit(id).create(Team.sharded));
            item.set(128,128,135);
            for(int i=0;i<8;i++){
                clear();
                float progress=in.readFloat();
                for(int n=0;n<units.length;n++){
                    int type=in.readShort();
                    float elevation=in.readFloat();
                    units[n]=make(type,in.readFloat(),in.readFloat(),elevation);
                }
                PayloadBlock.pushOutput(item,progress);
                for(Unit u:units){
                    vel(in,u,"contact "+id+" "+u.type+" "+progress+" at "+u.x+","+u.y);
                    impulses++;
                }
            }
        }
        clear();
    }
    @SuppressWarnings("unchecked")
    static void entry(DataInputStream in)throws IOException{
        for(int i=0;i<320;i++){
            Vars.world.resize(32,32).fill();
            int block=in.readShort(),kind=in.readShort();
            var tile=Vars.world.tile(16,16);
            tile.setBlock(Vars.content.block(block),Team.sharded,2);
            var b=(PayloadBlockBuild<UnitPayload>)tile.build;
            var u=Vars.content.unit(kind).create(Team.sharded);
            u.set(in.readFloat(),in.readFloat());
            u.rotation=135f;
            b.handlePayload(b,new UnitPayload(u));
            for(int tick=0;tick<=36;tick++){
                Time.delta=in.readFloat();
                boolean reached=tick>0&&b.moveInPayload(block!=404&&block!=405&&block!=417);
                String key="entry "+b.block+"/"+kind+" trial="+i+" tick="+tick;
                if(in.readBoolean()!=reached)throw new AssertionError(key+" arrival");
                for(float v:new float[]{b.payVector.x,b.payVector.y,b.payRotation,u.x,u.y,u.rotation}){
                    CheckTerrain.equal(key,in.readFloat(),v);
                }
                entries++;
            }
        }
    }
    static void ride(DataInputStream in)throws IOException{
        var units=new Unit[8];
        for(int i=0;i<20;i++){
            Vars.world.resize(32,32).fill();
            var tile=Vars.world.tile(16,16);
            int id=in.readShort(),dir=in.readUnsignedByte();
            tile.setBlock(Vars.content.block(id),Team.sharded,dir);
            Building b=tile.build;
            b.updateProximity();
            Time.clear();Time.time=240;Time.setInternalTime(240);
            var box=new BuildPayload(Vars.content.block(217),Team.sharded);
            if(b instanceof PayloadConveyorBuild c)c.handlePayload(c,box);
            else ((PayloadSource.PayloadSourceBuild)b).payload=box;
            for(int tick=0;tick<180;tick++){
                CheckDucts.clock(in);
                b.enabled=in.readBoolean();
                clear();
                for(int n=0;n<units.length;n++){
                    units[n]=make(in.readShort(),in.readFloat(),in.readFloat(),in.readFloat());
                }
                if(b instanceof PayloadConveyorBuild c)c.update();
                else ((PayloadSource.PayloadSourceBuild)b).moveOutPayload();
                for(Unit u:units){
                    if(u.tileOn()!=null&&u.tileOn().build==b&&u.isGrounded()&&!u.type.hovering)b.unitOn(u);
                    String key="ride "+b.block+"/"+dir+" "+u.type+" tick="+tick;
                    CheckTerrain.equal(key+" x",in.readFloat(),u.x);
                    CheckTerrain.equal(key+" y",in.readFloat(),u.y);
                    vel(in,u,key);
                    rides++;
                }
            }
        }
        clear();
    }
    public static void main(String[] args)throws Exception{
        Version.init();CheckTerrain.init();
        Groups.resize(-80,-80,480,480);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"payload-motion.bin"))))){
            push(in);entry(in);ride(in);
            if(in.read()!=-1)throw new AssertionError("trailing motion data");
        }
        System.out.println("OK payload contact build="+Version.buildString()+" impulses="+impulses+" entries="+entries+" rides="+rides);
    }
}
