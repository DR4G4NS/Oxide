import arc.Core;
import arc.util.Time;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.io.TypeIO;
import mindustry.net.Net;
import mindustry.world.Tile;
import mindustry.world.blocks.defense.TargetDummy.TargetDummyBuild;

/** Use the generated target entity to check both simulation and full save/sync records. */
public final class CheckDummies {
    static int scenario,step,ticks,errors,packets,records,hits,flying;
    static final Set<String> seen=new HashSet<>();
    static void fail(String field,String detail){
        errors++;
        if(seen.add(scenario+"/"+field) && seen.size()<=50)
            System.err.println("dummy "+scenario+" tick="+step+" "+field+" "+detail);
    }
    static void eq(String field,float reference,float actual) {
        if(reference!=actual)fail(field,"jar="+reference+" oxide="+actual);
    }
    static byte[] blob(DataInputStream in)throws IOException{
        byte[] buf=new byte[in.readUnsignedShort()];
        in.readFully(buf);
        return buf;
    }
    static void check(String field,byte[] jar,byte[] raw){
        int i=Arrays.mismatch(jar,raw);
        if(i!=-1)fail(field,"byte "+i+" jar="+HexFormat.of().formatHex(jar)+" oxide="+HexFormat.of().formatHex(raw));
    }
    static void configure(TargetDummyBuild b,byte[] raw){
        if(raw.length==0)return;
        var bytes=new ByteArrayInputStream(raw);
        var data=TypeIO.readObject(new Reads(new DataInputStream(bytes)));
        if(bytes.available()!=0 || !(data instanceof int[]))fail("configuration","incomplete object");
        b.configured(null,data);
    }
    static void snapshots(DataInputStream in,TargetDummyBuild b,int id)throws IOException{
        var bytes=new ByteArrayOutputStream();
        var write=new Writes(new DataOutputStream(bytes));
        TypeIO.writeObject(write,b.config());
        check("config",bytes.toByteArray(),blob(in));
        bytes.reset();
        b.writeAll(write);
        var body=bytes.toByteArray();
        var view=ByteBuffer.wrap(body);
        if(view.getInt(body.length-21)!=b.unit.id)fail("reference","wrong live id");
        view.putInt(body.length-21,id);
        check("building",body,blob(in));
        bytes.reset();
        b.unit.writeSync(write);
        check("sync",bytes.toByteArray(),blob(in));
        bytes.reset();
        b.unit.write(write);
        check("save",bytes.toByteArray(),blob(in));
        records+=4;
    }
    static void run(DataInputStream in)throws IOException{
        Groups.clear();
        Time.clear();
        Time.time=0;
        Time.delta=1;
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var team=Team.get(in.readUnsignedByte());
        Vars.state.rules.waveTeam=Team.get(in.readUnsignedByte());
        var tile=Vars.world.tile(20,24);
        tile.setBlock(Vars.content.block(419),team,0);
        var b=(TargetDummyBuild)tile.build;
        configure(b,blob(in));
        int previous=-1;
        for(step=0;step<720;step++){
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            boolean removed=in.readBoolean();
            Unit before=b.unit;
            if(removed)before.remove();
            configure(b,blob(in));
            if(before!=null && !removed){
                before.update();
                eq("free x",before.x,in.readFloat());
                eq("free y",before.y,in.readFloat());
                eq("free vx",before.vel.x,in.readFloat());
                eq("free vy",before.vel.y,in.readFloat());
            }
            b.update();
            var u=b.unit;
            u.vel.add(in.readFloat(),in.readFloat());
            float hit=in.readFloat();
            if(hit>0){
                u.damage(hit);
                b.damage(hit);
                hits++;
                eq("indestructible",b.health,b.maxHealth);
            }
            int id=in.readInt();
            eq("team",u.team.id,in.readUnsignedByte());
            eq("hits",b.hits,in.readInt());
            eq("displayed hits",b.hitsDisplay,in.readInt());
            eq("x",u.x,in.readFloat());
            eq("y",u.y,in.readFloat());
            eq("vx",u.vel.x,in.readFloat());
            eq("vy",u.vel.y,in.readFloat());
            eq("elevation",u.elevation,in.readFloat());
            eq("rotation",u.rotation,in.readFloat());
            eq("health",u.health,in.readFloat());
            eq("size",u.hitSize,in.readFloat());
            eq("armor",u.armor,in.readFloat());
            eq("total",b.total,in.readFloat());
            eq("reset",b.reset,in.readFloat());
            eq("time",b.time,in.readFloat());
            eq("dps",b.dps,in.readFloat());
            eq("display total",b.totalDisplay,in.readFloat());
            eq("display time",b.timeDisplay,in.readFloat());
            if(u.isFlying())flying++;
            if((id!=previous)!=(before!=u))fail("creation","tick");
            if(id!=previous){
                var packet=new UnitTetherBlockSpawnedCallPacket();
                packet.id=id;
                packet.tile=tile;
                var bytes=new ByteArrayOutputStream();
                bytes.write(Net.getPacketId(packet));
                packet.write(new Writes(new DataOutputStream(bytes)));
                check("spawn",bytes.toByteArray(),blob(in));
                packets++;
            }
            if(in.readBoolean())snapshots(in,b,id);
            previous=id;
            ticks++;
        }
    }
    static int shots,contacts;
    static void shoot(DataInputStream in)throws IOException{
        float size=in.readFloat();
        boolean boost=in.readBoolean();
        float y=in.readFloat();
        Time.clear();
        Time.delta=1;
        Time.time=0;
        Groups.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        for(int iy=0;iy<40;iy++)for(int x=0;x<40;x++)
            Vars.world.tiles.set(x,iy,new Tile(x,iy,33,0,0));
        var tile=Vars.world.tile(20,24);
        tile.setBlock(Vars.content.block(419),Team.crux,0);
        var b=(TargetDummyBuild)tile.build;
        b.configured(null,new int[]{0,boost?1:0,6,120,Float.floatToIntBits(size)});
        for(int i=0;i<16;i++){
            Time.time++;
            if(b.unit!=null)b.unit.update();
            b.update();
        }
        b.unit.updateLastPosition();
        Vars.state.teams.updateTeamStats();
        Groups.unit.updatePhysics();
        var bullet=Vars.content.bullet(6).create(null,Team.sharded,96,y,0,26f,1f,1f,null,null,164,y);
        step=0;
        while(bullet.isAdded() && ++step<=64){
            Groups.bullet.updatePhysics();
            Groups.bullet.update();
            Groups.bullet.collide();
        }
        String label="shot "+size+"/"+boost+"/"+y+" ";
        eq(label+"ticks",step,in.readInt());
        eq(label+"hits",b.hits,in.readInt());
        eq(label+"total",b.total,in.readFloat());
        eq(label+"block",b.health,in.readFloat());
        eq(label+"hp",b.unit.health,in.readFloat());
        eq(label+"vx",b.unit.vel.x,in.readFloat());
        eq(label+"vy",b.unit.vel.y,in.readFloat());
        shots++;
        contacts+=b.hits;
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
                Path.of(args[0],"dummies.bin"))))){
            for(scenario=0;scenario<12;scenario++)run(in);
            if(in.read()!=-1 || errors!=0)throw new AssertionError("dummy mismatches="+errors);
        }
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(
                Path.of(args[0],"dummy-hits.bin"))))){
            while(in.available()>0)shoot(in);
            if(errors!=0||shots!=204)throw new AssertionError("dummy contacts="+errors+" shots="+shots);
        }
        System.out.printf("OK dummies build=%s cases=%d ticks=%d hits=%d flying=%d records=%d spawns=%d shots=%d contacts=%d%n",
            Version.buildString(),scenario,ticks,hits,flying,records,packets,shots,contacts);
    }
}
