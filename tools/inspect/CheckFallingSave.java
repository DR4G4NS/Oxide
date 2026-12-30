import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.entities.EntityCollisions;
import mindustry.gen.*;
import mindustry.io.*;
import mindustry.world.blocks.payloads.UnitPayload;

/** Compare flight before and after a world read, including the newly
 * restored controllers and passengers that update before their carrier. */
public final class CheckFallingSave {
    static int samples, bodies, packets, replicated, holds;
    static String context;
    static void check(String key,int rust,int jar) {
        if (rust!=jar) throw new AssertionError(context+" "+key+" Rust="+rust+" JAR="+jar);
    }
    static void close(String key,float rust,float jar) {
        CheckTerrain.equal(context+" "+key,rust,jar);
    }

    static void passengers(DataInputStream in,Unit unit) throws Exception {
        int n=in.readUnsignedByte();
        check("passengers",n,unit instanceof Payloadc p?p.payloads().size:0);
        if(unit instanceof Payloadc carrier){
            for(var cargo:carrier.payloads()){
                var child=((UnitPayload)cargo).unit;
                check("passenger kind",in.readShort(),child.type.id);
                close("passenger x",in.readFloat(),child.x);
                close("passenger y",in.readFloat(),child.y);
                close("passenger rotation",in.readFloat(),child.rotation);
                holds++;
                passengers(in,child);
            }
        }
    }

    static void body(DataInputStream in,Unit unit) throws Exception {
        check("id",in.readInt(),unit.id);
        check("type",in.readShort(),unit.type.id);
        check("team",in.readUnsignedByte(),unit.team.id);
        if(in.readBoolean()!=unit.spawnedByCore)throw new AssertionError(context+" origin");
        close("x",in.readFloat(),unit.x);
        close("y",in.readFloat(),unit.y);
        close("vx",in.readFloat(),unit.vel.x);
        close("vy",in.readFloat(),unit.vel.y);
        close("rotation",in.readFloat(),unit.rotation);
        close("health",in.readFloat(),unit.health);
        close("elevation",in.readFloat(),unit.elevation);
        close("shield",in.readFloat(),unit.shield);
        check("item",in.readShort(),unit.stack.item==null?-1:unit.stack.item.id);
        check("amount",in.readInt(),unit.stack.amount);
        passengers(in,unit);
        bodies++;
    }

    static void sync(DataInputStream in) throws Exception {
        sync(in, false);
    }
    static int mounts, shooting;

    static void sync(DataInputStream in,boolean commands) throws Exception {
        sync(in,commands,false);
    }

    static void sync(DataInputStream in,boolean commands,boolean formerPilot) throws Exception {
        int frames=in.readUnsignedShort(), offset=0;
        for(int f=0;f<frames;f++){
            int length=in.readInt();
            var rpc=new EntitySnapshotCallPacket();
            rpc.read(Reads.get(new DataInputStream(new ByteArrayInputStream(in.readNBytes(length)))),length);
            rpc.handled();
            var data=new DataInputStream(new ByteArrayInputStream(rpc.data));
            for(int i=0;i<rpc.amount;i++){
                var u=Groups.unit.index(offset++);
                int id=data.readInt();
                check("sync id",id,u.id);
                int cls=data.readUnsignedByte();
                check("sync class",cls,u.classId());
                Unit copy=(Unit)EntityMapping.map(cls).get();
                copy.id=id;
                if(commands)copy.setType(u.type);
                copy.readSync(Reads.get(data));
                copy.snapSync();
                check("sync type",copy.type.id,u.type.id);
                close("sync health",copy.health,u.health);
                close("sync elevation",copy.elevation,u.elevation);
                close("sync shield",copy.shield,u.shield);
                close("sync x",copy.x,u.x);
                close("sync y",copy.y,u.y);
                close("sync vx",copy.vel.x,u.vel.x);
                close("sync vy",copy.vel.y,u.vel.y);
                close("sync rotation",copy.rotation,u.rotation);
                check("sync hold",copy instanceof Payloadc a?a.payloads().size:0,
                                  u instanceof Payloadc b?b.payloads().size:0);
                if(commands && u.health<=0){
                    if(u.spawnedByCore || formerPilot){
                        if(copy.spawnedByCore!=u.spawnedByCore) throw new AssertionError(context+" origin");
                        if(copy.isPlayer()!=u.isPlayer()) throw new AssertionError(context+" pilot");
                        close("pilot aim x",copy.aimX,u.aimX);
                        close("pilot aim y",copy.aimY,u.aimY);
                        if(formerPilot){
                            check("mine tile", copy.mineTile == null ? -1 : copy.mineTile.pos(),
                                u.mineTile == null ? -1 : u.mineTile.pos());
                            check("held item",copy.stack.item.id,u.stack.item.id);
                            check("held amount",copy.stack.amount,u.stack.amount);
                            check("builder enabled",copy.updateBuilding?1:0,u.updateBuilding?1:0);
                            check("plans",copy.plans.size,u.plans.size);
                            for(int p=0;p<u.plans.size;p++){
                                var sent=copy.plans.get(p);
                                var held=u.plans.get(p);
                                check("site",sent.tile().pos(),held.tile().pos());
                                check("breaking",sent.breaking?1:0,held.breaking?1:0);
                                if(!held.breaking){
                                    check("block",sent.block.id,held.block.id);
                                    check("rotation",sent.rotation,held.rotation);
                                }
                            }
                        }
                    }
                    if(copy.isShooting!=u.isShooting)throw new AssertionError(context+" shooting expected "+u.isShooting);
                    check("mounts",copy.mounts.length,u.mounts.length);
                    for(int m=0;m<u.mounts.length;m++){
                        var a=copy.mounts[m];
                        var b=u.mounts[m];
                        if(a.shoot!=b.shoot || a.rotate!=b.rotate)
                            throw new AssertionError(context+" mount "+m+" Rust="+a.shoot+"/"+a.rotate+" JAR="+b.shoot+"/"+b.rotate);
                        if(b.rotate||b.shoot){
                            close("mount aim x",a.aimX,b.aimX);
                            close("mount aim y",a.aimY,b.aimY);
                        }
                        mounts++;
                        if(b.shoot)shooting++;
                    }
                }
                replicated++;
            }
            if(data.available()!=0)throw new AssertionError(context+" trailing unit bytes");
            packets++;
        }
        check("sync population",offset,Groups.unit.size());
    }

    static void step(){
        for(int i=0;i<Groups.unit.size();){
            var u=Groups.unit.index(i);
            if(u.health<=0)u.update();
            if(u.isAdded())i++;
        }
    }

    static void run(Path dir,String label,boolean live) throws Exception {
        if(label.equals("world")){
            Groups.clear();
            Groups.updatePooling();
            Vars.state.stats.enemyUnitsDestroyed=0;
            try(var input=new DataInputStream(Files.newInputStream(dir.resolve("entities.bin")))){
                SaveIO.getSaveWriter().readWorldEntities(input,EntityMapping.idMap,new SaveReadState(Vars.world.context));
                if(input.read()!=-1)throw new AssertionError("world trailing data");
            }
        }else CheckWorldSave.load(dir.resolve(label+".msav"));
        for(var u:Groups.unit.copy()){
            if(live && u.type.flying){
                u.health=-11.5f;
                u.killed();
            }
        }
        if(live){
            for(int i=0;i<11;i++)step();
            SaveIO.write(new arc.files.Fi(dir.resolve("official.msav").toFile()));
        }
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(
                dir.resolve(live?"live.bin":"native.bin"))))){
            for(int step=0;step<=60;step++){
                Time.time=step;
                if(step>0)step();
                context=label+" t="+step;
                check("population",in.readUnsignedShort(),Groups.unit.size());
                check("destroyed",in.readInt(),Vars.state.stats.enemyUnitsDestroyed);
                for(var u:Groups.unit.copy()){
                    context=label+" t="+step+" "+u.type.name;
                    body(in,u);
                }
                sync(in);
                samples++;
            }
            if(in.read()!=-1)throw new AssertionError(context+" trailing samples");
        }
    }

    public static void main(String[] args) throws Exception {
        var dir=Path.of(args[0]);
        Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods=new mindustry.mod.Mods();
        Vars.collisions=new EntityCollisions();
        Time.delta=1f;
        run(dir,"before",true);
        for(String label: new String[]{"fall","after-json","official","world"})run(dir,label,false);
        System.out.println("OK falling save build="+Version.buildString()+" samples="+samples+
            " bodies="+bodies+" frames="+packets+" syncs="+replicated+" passengers="+holds);
    }
}
