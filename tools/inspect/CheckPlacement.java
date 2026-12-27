import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.*;

/** Exercise the official Build entry point on real initialized tiles. */
public final class CheckPlacement {
    static final int width=36,center=18;
    static int maps,cases,allowed,errors;
    static final Map<String,Integer> reasons=new LinkedHashMap<>();
    static final Map<String,String> examples=new LinkedHashMap<>();
    static final boolean[] present=new boolean[447];

    static Team configure(int profile) throws Exception {
        Vars.state=new GameState();
        Vars.state.set(GameState.State.playing);
        var r=Vars.state.rules;
        r.enemyCoreBuildRadius=0f;
        r.waves=profile==5||profile==6;
        r.planet=profile==1||profile==3||profile==9?Planets.erekir:Planets.serpulo;
        r.env=r.planet.defaultEnv;
        r.editor=profile==4;
        r.infiniteResources=profile==2||profile==3;
        r.hideBannedBlocks=profile==6;
        r.lighting=r.fog=r.allowEditWorldProcessors=profile==7;
        r.staticFog=false;
        r.coreBuildAndConfig=profile==8||profile==9;
        r.borderDarkness=profile!=10;
        if(profile>=5&&profile<=7)for(int b:new int[]{216,217,264,325})r.bannedBlocks.add(Vars.content.block(b));
        if(profile==8)for(int b:new int[]{251,339,410,420,427,429})r.revealedBlocks.add(Vars.content.block(b));
        if(profile==11){
            r.limitMapArea=true;
            r.limitX=center-5;r.limitY=center-6;r.limitWidth=7;r.limitHeight=9;
        }
        return r.waves?Team.crux:Team.sharded;
    }

    static void check(DataInputStream in)throws Exception {
        int profile=in.readUnsignedByte(),ground=in.readShort(),x=in.readUnsignedByte(),y=in.readUnsignedByte();
        Team team=configure(profile);
        Arrays.fill(present,false);
        present[ground]=true;
        for(int ty=0;ty<width;ty++)for(int tx=0;tx<width;tx++)Vars.world.tiles.set(tx,ty,new Tile(tx,ty,ground,0,0));
        int patches=in.readShort();
        for(int i=0;i<patches;i++){
            int px=in.readUnsignedByte(),py=in.readUnsignedByte(),f=in.readShort(),o=in.readShort(),w=in.readShort();
            Vars.world.tiles.set(px,py,new Tile(px,py,f,o,w));
            present[f]=present[o]=present[w]=true;
        }
        int n=0;
        while(true){
            int id=in.readShort();
            if(id==-1)break;
            int rotation=in.readUnsignedByte();
            var block=Vars.content.block(id);
            if(!block.canBeBuilt())throw new AssertionError(block.name);
            if(rotation==0)n++;
            boolean oxide=in.readBoolean();
            boolean jar=Build.validPlace(block,team,x,y,rotation);
            if(jar!=oxide){
                String key=block.name+"="+jar;
                reasons.merge(key,1,Integer::sum);
                examples.putIfAbsent(key,"profile="+profile+" floor="+Vars.content.block(ground).name+" x="+x+" y="+y+
                    " map="+maps+" rot="+rotation);
                errors++;
            }
            cases++;
            if(jar)allowed++;
        }
        if(n!=Vars.content.blocks().count(Block::canBeBuilt))throw new AssertionError("tested "+n+" blocks");
        maps++;
    }

    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        Vars.world.resize(width,width).fill();
        // Populate the indexer's presence bitmap for each test layout without
        // firing a full world-load event between adjacent floor samples.
        var field=BlockIndexer.class.getDeclaredField("blocksPresent");
        field.setAccessible(true);
        field.set(Vars.indexer,present);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"sites.bin"))))){
            while(in.available()>0)check(in);
        }
        for(var e:reasons.entrySet())System.err.println(e.getKey()+" "+e.getValue()+" "+examples.get(e.getKey()));
        if(errors!=0)throw new AssertionError("placement errors="+errors+" cases="+cases+" allowed="+allowed);
        System.out.println("OK placement build="+Version.buildString()+" maps="+maps+" cases="+cases+" allowed="+allowed);
    }
}
