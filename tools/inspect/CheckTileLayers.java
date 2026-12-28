import arc.Core;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.logic.*;
import mindustry.net.*;

/** Exercise the initialized processor, world tile callbacks and reliable
 * remote calls. Each step checks both the requested cell and its neighbors. */
public final class CheckTileLayers {
    static final List<byte[]> frames=new ArrayList<>();
    static int programs,cells,packets,errors;
    static class Server extends Net {
        Server(){super(null);}
        public boolean active(){return true;}
        public boolean server(){return true;}
        public boolean client(){return false;}
        public void send(Object message,boolean reliable){
            if(!reliable || !(message instanceof Packet p))throw new AssertionError("unexpected packet "+message);
            var out=new ByteArrayOutputStream();
            p.write(Writes.get(new DataOutputStream(out)));
            byte[] data=out.toByteArray();
            out.reset();
            out.write(0);
            out.write(data.length+4);
            out.write(Net.getPacketId(p));
            out.write(0);
            out.write(data.length);
            out.write(0);
            out.writeBytes(data);
            frames.add(out.toByteArray());
        }
    }
    static void fail(String label){
        if(++errors<=14)System.err.println("edit "+programs+" "+label);
    }
    static void cell(DataInputStream in,int x,int y)throws IOException{
        var t=Vars.world.tile(x,y);
        int floor=in.readShort(),ore=in.readShort(),block=in.readShort(),color=in.readInt(),origin=in.readInt();
        int team=-1,rotation=-1;
        float hp=-1;
        if(origin!=-1){
            team=in.readUnsignedByte();
            rotation=in.readUnsignedByte();
            hp=in.readFloat();
        }
        if(t.extraData!=color)fail("color "+x+","+y+" Rust="+color+" Java="+t.extraData);
        var b=t.build;
        if(t.floorID()!=floor || t.overlayID()!=ore || t.blockID()!=block || (b==null?-1:b.pos())!=origin ||
           (b!=null && (b.team.id!=team || b.rotation!=rotation || b.health!=hp))){
            fail("at "+x+","+y+" Rust="+floor+","+ore+","+block+","+origin+","+team+","+rotation+","+hp+
                 " Java="+t.floorID()+","+t.overlayID()+","+t.blockID()+","+(b==null?"-":b.pos()+","+b.team.id+","+b.rotation+","+b.health));
        }
        cells++;
    }
    static void run(DataInputStream in)throws Exception{
        String code=in.readUTF();
        int block=in.readShort();
        var exec=new LExecutor();
        exec.team=Team.sharded;
        exec.privileged=true;
        exec.load(LAssembler.assemble(code,true));
        if(block>=0)exec.optionalVar("chosen").setobj(Vars.content.block(block));
        frames.clear();
        for(int i=0;i<exec.instructions.length;i++)exec.runOnce();
        int count=in.readInt();
        if(count!=frames.size())fail(code+" block "+block+" calls Rust="+count+" Java="+frames.size());
        for(int i=0;i<count;i++){
            byte[] rust=in.readNBytes(in.readInt());
            if(i<frames.size()&&!Arrays.equals(rust,frames.get(i))){
                fail(code+" Rust="+Arrays.toString(rust)+" Java="+Arrays.toString(frames.get(i)));
            }
            packets++;
        }
        var spawns=Vars.spawner.getSpawns();
        int n=in.readInt();
        if(n!=spawns.size)fail("marker count "+code+" Rust="+n+" Java="+spawns.size);
        for(int i=0;i<n;i++){
            int pos=in.readInt();
            if(i<spawns.size && pos!=spawns.get(i).pos())fail("marker order "+code+" index="+i);
        }
        for(int x=6;x<=11;x++)for(int y=6;y<=11;y++)cell(in,x,y);
        for(int x=0;x<=1;x++)for(int y=0;y<=1;y++)cell(in,x,y);
        cell(in,31,31);
        programs++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        Path dir=Path.of(args[0]);
        CheckWorldSave.setup(dir);
        Vars.netClient=new NetClient();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        CheckWorldSave.load(dir.resolve("layers-before.msav"));
        Vars.net=new Server();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("layers.bin"))))){
            for(int i=0;i<934;i++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing data");
        }
        if(errors>0)throw new AssertionError(errors+" layer mismatches");
        System.out.println("OK layers build="+Version.buildString()+" programs="+programs+" cells="+cells+" packets="+packets+" markers="+Vars.spawner.countSpawns());
    }
}
