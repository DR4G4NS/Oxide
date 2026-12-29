import arc.util.Time;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.logic.LAccess;
import mindustry.net.*;
import mindustry.world.Tile;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Inspect core ownership, shared items and both sides of the delayed SetTile. */
public final class CheckCoreCapture {
    static final List<Packet> sent = new ArrayList<>();
    static int readings, removed, published, layouts;
    static final float lethal = 100_000;
    static String context;
    static Tile site;

    static void eq(String key, Object rust, Object jar){
        if(!Objects.equals(rust, jar))
            throw new AssertionError(context+" sample="+readings+" "+key+" Rust="+rust+" JAR="+jar);
    }

    static void wire(DataInputStream in) throws Exception {
        eq("frames", in.readUnsignedByte(), sent.size());
        for(var expected : sent){
            ByteBuffer buf = ByteBuffer.wrap(in.readNBytes(in.readUnsignedShort()));
            // Compare the full position of a removed block even when
            // a handled packet can only resolve the reference to null.
            if(expected instanceof BuildDestroyedCallPacket destroyed){
                eq("position bytes",buf.limit(),8);
                eq("position",buf.getInt(4),destroyed.build.pos());
            }
            Packet actual;
            var server=Vars.net;
            try {
                Vars.net=CheckRoundState.recipient;
                actual=(Packet)CheckRoundState.codec.read(buf);
                eq("trailing bytes",buf.remaining(),0);
                actual.handled();
            } finally {
                Vars.net=server;
            }
            eq("call",actual.getClass(),expected.getClass());
            if(actual instanceof SetTileCallPacket p){
                var q=(SetTileCallPacket)expected;
                eq("tile",p.tile,q.tile);
                eq("owner",p.team,q.team);
                eq("block",p.block,q.block);
                eq("rotation",p.rotation,q.rotation);
                published++;
            }else{
                // Deserialization resolves the building using the current
                // tile, which can already be empty or have a new owner.
                var q=(BuildDestroyedCallPacket)expected;
                eq("target",((BuildDestroyedCallPacket)actual).build,q.build.tile.build);
                removed++;
            }
        }
        sent.clear();
    }

    static void sample(DataInputStream in) throws Exception {
        readings++;
        eq("owner",(int)in.readShort(),site.build==null ? -1 : site.team().id);
        if(site.build instanceof CoreBuild b){
            eq("kind",in.readShort(),b.block.id);
            eq("hp",in.readFloat(),b.health);
            eq("source",in.readUnsignedByte(),b.lastDamage.id);
            eq("protected",in.readBoolean(),b.iframes>0);
        }
        for(int id : new int[]{0,1,2,5}){
            Team team=Team.get(id);
            eq("core count team "+id,in.readUnsignedByte(),team.cores().size);
            for(var b:team.cores()) eq("registered pos "+id,in.readInt(),b.pos());
            if(team.core()!=null) eq("shared copper "+id,in.readInt(),team.core().items.get(Items.copper));
        }
        eq("overlay",in.readShort(),site.overlayID());
        var spawns=Vars.spawner.getSpawns();
        eq("spawns",in.readUnsignedByte(),spawns.size);
        for(var tile:spawns) eq("spawn",in.readInt(),tile.pos());
        wire(in);
    }

    static void run(DataInputStream in) throws Exception {
        Vars.world.setGenerating(true);
        Vars.world.clearBuildings();
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.state.set(GameState.State.playing);
        Vars.indexer=new BlockIndexer();
        Vars.spawner=new WaveSpawner();
        Vars.world.tiles.fill();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Vars.world.setGenerating(false);
        var r=Vars.state.rules;
        var block=Vars.content.block(in.readShort());
        int mode=in.readUnsignedByte();
        context=block.name+" mode="+mode;
        String sector=in.readUTF();
        if(!sector.isEmpty()){
            String[] parts=sector.split("-");
            r.sector=Vars.content.planets().find(p->p.name.equals(parts[0])).sectors.get(Integer.parseInt(parts[1]));
            r.sector.info=new SectorInfo();
        }
        boolean capture=mode<3 || mode>7;
        r.coreCapture=capture && mode!=13;
        r.blockHealthMultiplier=mode==12?2.5f:1f;
        r.canGameOver=false;
        r.damageExplosions=false;
        r.coreDestroyClear=false;
        site=Vars.world.tile(10,10);
        site.setBlock(block,Team.crux,0);
        Vars.indexer.addIndex(site);
        var other=Vars.world.tile(29,29);
        int extra=in.readUnsignedByte();
        if(mode==6){
            other.setOverlayQuiet(Blocks.spawn);
            Vars.spawner.getSpawns().add(other);
        }
        if(extra!=0){
            other.setBlock(block,Team.get(extra),0);
            Vars.indexer.addIndex(other);
            other.build.items.set(Items.copper,137);
        }
        site.build.items.set(Items.copper,207);
        sample(in);
        if(mode==15){
            var b=Bullet.create();
            b.type=UnitTypes.flare.weapons.first().bullet;
            b.team=Team.sharded;
            b.damage=125;
            b.buildingDamageMultiplier=b.type.buildingDamageMultiplier;
            site.build.collision(b);
        }else if(mode!=2)site.build.damage(Team.sharded,125f);
        sample(in);
        if(mode==13)r.coreCapture=true;
        if(mode!=2)site.build.damage(mode==14 ? Team.get(5) : Team.crux,10f);
        sample(in);
        switch(mode){
            case 1,13,14,15 -> site.build.damage(lethal);
            case 2,10 -> site.build.setProp(LAccess.health,0d);
            case 12 -> site.build.damage(null,lethal);
            default -> site.build.damage(Team.sharded,lethal);
        }
        sample(in);
        if(capture){
            site.build.damage(Team.crux,lethal);
            if(mode==11)site.build.damage(lethal);
        }
        sample(in);
        Time.update();
        sample(in);
        if(capture){
            site.build.damage(Team.crux,50f);
            sample(in);
            site.build.damage(Team.crux,lethal);
            sample(in);
            Time.update();
            sample(in);
        }
        layouts++;
    }

    public static void main(String[] args) throws Exception {
        Path dir=Path.of(args[0]);
        CheckRoundState.init(dir);
        Vars.net=new Net(null){
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public void send(Object o,boolean reliable){
                if(o instanceof BuildDestroyedCallPacket || o instanceof SetTileCallPacket){
                    if(!reliable)throw new AssertionError("unreliable "+o);
                    sent.add((Packet)o);
                }
            }
        };
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("capture.bin"))))){
            while(in.available()>0)run(in);
        }
        Vars.net=CheckRoundState.recipient;
        Vars.player=Player.create();
        Vars.customMapDirectory=new arc.files.Fi(dir.toFile());
        Vars.maps=new mindustry.maps.Maps();
        Vars.waves=new Waves();
        CheckWorldSave.load(dir.resolve("captured.msav"));
        CheckCampaign.stopPathfinder();
        var loaded=(CoreBuild)Vars.world.build(10,10);
        eq("MSAV owner",5,loaded.team.id);
        eq("MSAV source",Team.derelict,loaded.lastDamage);
        eq("MSAV protection",-1f,loaded.iframes);
        eq("MSAV hp",loaded.maxHealth,loaded.health);
        CheckCoreStock.run(dir);
        CheckCoreChoices.saved(dir);
        System.out.println("OK core capture build="+Version.buildString()+" layouts="+layouts+" samples="+readings+
            " destroyed="+removed+" published="+published+" saves=1");
    }
}
