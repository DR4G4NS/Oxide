import arc.Events;
import arc.math.Mathf;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.game.Team;
import mindustry.entities.*;
import mindustry.game.EventType;
import mindustry.gen.Groups;
import mindustry.world.Tile;
import mindustry.world.blocks.environment.Floor;
import mindustry.world.meta.Attribute;

/** Test actual Puddles.deposit with the complete initialized registry of
 * floors and liquids, including liquid-on-liquid reactions and RNG state. */
public final class CheckSpills {
    static int cases;
    static void check(DataInputStream data,int mode,int floor,int first,int second,float amount) throws IOException {
        String label="mode="+mode+" floor="+floor+" first="+first+" liquid="+second+" amount="+amount;
        Tile t=new Tile(16,16,floor,0,0);
        Vars.world.tiles.set(16,16,t);
        Vars.world.tiles.setPuddle(t.array(),null);
        Vars.world.tiles.setFire(t.array(),null);
        Groups.bullet.clear();
        Mathf.rand.setSeed(1111);
        if(first>=0) Puddles.deposit(t,Vars.content.liquid(first),30f);
        Puddles.deposit(t,Vars.world.tile(15,16),Vars.content.liquid(second),amount);
        var puddle=Puddles.get(t);
        if(data.readBoolean()!=(puddle!=null)) throw new AssertionError(label+" puddle present="+(puddle!=null));
        if(puddle!=null){
            CheckTerrain.equal(label+" liquid id",data.readShort(),puddle.liquid.id);
            CheckTerrain.equal(label+" amount",data.readFloat(),puddle.amount);
            CheckTerrain.equal(label+" accepting",data.readFloat(),puddle.accepting);
            CheckTerrain.equal(label+" x",data.readFloat(),puddle.x);
            CheckTerrain.equal(label+" y",data.readFloat(),puddle.y);
        }
        if(data.readBoolean()!=(Fires.get(t)!=null)) throw new AssertionError(label+" fire");
        CheckTerrain.equal(label+" bullets",data.readInt(),Groups.bullet.size());
        if(data.readLong()!=Mathf.rand.nextLong()) throw new AssertionError(label+" RNG");
        ++cases;
    }
    static void cells(Path dir) throws IOException {
        try(var data=new DataInputStream(Files.newInputStream(dir.resolve("cells.bin")))){
            for(int mode=0;mode<6;mode++){
                Groups.clear();
                Vars.world.resize(32,32).fill();
                for(int y=0;y<32;++y) for(int x=0;x<32;++x)
                    Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
                Events.fire(new EventType.WorldLoadEvent());
                Tile center=Vars.world.tile(16,16), tank=mode==1?Vars.world.tile(16,17):center;
                Vars.state.rules.fire=mode!=5;
                if(mode==0 || mode==1 || mode>=4) {
                    tank.setBlock(Blocks.liquidRouter,Team.sharded);
                    tank.build.liquids.add(Liquids.water,100f);
                }
                Puddles.deposit(center,Liquids.neoplasm,15f);
                if(mode>=2) Puddles.deposit(Vars.world.tile(17,16),Liquids.water,mode==2?20f:45f);
                for(int tick=1;tick<=480;tick++){
                    String label="cell mode="+mode+" tick="+tick;
                    Groups.all.update();
                    if(tick==360 && tank.build!=null) {
                        float hp=tank.build.health,water=tank.build.liquids.get(Liquids.water);
                        try(var sync=new DataInputStream(new ByteArrayInputStream(data.readNBytes(data.readInt())))) {
                            tank.build.readSync(new arc.util.io.Reads(sync),tank.build.version());
                            if(sync.read()!=-1) throw new AssertionError(label+" trailing router sync");
                        }
                        CheckTerrain.equal(label+" synced health",hp,tank.build.health);
                        CheckTerrain.equal(label+" synced liquid",water,tank.build.liquids.get(Liquids.water));
                    }
                    CheckTerrain.equal(label+" liquid",data.readFloat(),tank.build==null?-1:tank.build.liquids.get(Liquids.water));
                    CheckTerrain.equal(label+" health",data.readFloat(),tank.build==null?-1:tank.build.health);
                    var pools=new java.util.ArrayList<mindustry.gen.Puddle>();
                    for(Tile tile:Vars.world.tiles) {
                        var pool=Puddles.get(tile);
                        if(pool!=null) pools.add(pool);
                    }
                    pools.sort(java.util.Comparator.comparingInt(p->p.tile.pos()));
                    CheckTerrain.equal(label+" count",data.readInt(),pools.size());
                    for(var pool:pools) {
                        String id=label+" pos="+pool.tile.pos();
                        CheckTerrain.equal(id+" position",data.readInt(),pool.tile.pos());
                        CheckTerrain.equal(id+" liquid id",data.readShort(),pool.liquid.id);
                        CheckTerrain.equal(id+" amount",data.readFloat(),pool.amount);
                        CheckTerrain.equal(id+" accepting",data.readFloat(),pool.accepting);
                        CheckTerrain.equal(id+" x",data.readFloat(),pool.x);
                        CheckTerrain.equal(id+" y",data.readFloat(),pool.y);
                    }
                }
            }
            if(data.read()!=-1) throw new AssertionError("Trailing cell records");
        }
        System.out.println("OK CellLiquid conversion cases=6 ticks=480");
    }

    public static void main(String[] args)throws IOException {
        CheckTerrain.init();
        for(int y=0;y<32;y++)for(int x=0;x<32;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        Events.fire(new EventType.WorldLoadEvent());
        try(var data=new DataInputStream(Files.newInputStream(Path.of(args[0],"spills.bin")))){
            float[] heat={0f,0.5f,0.65f,2f,0f,0f};
            for(int mode=0;mode<heat.length;mode++){
                Vars.state.envAttrs.set(Attribute.heat,heat[mode]);
                Vars.state.rules.env=mode==4 ? 2 : 233;
                Vars.state.rules.fire=mode!=5;
                int floors=0;
                for(var block:Vars.content.blocks()) if(block instanceof Floor) {
                    CheckTerrain.equal("floor id",data.readShort(),block.id);
                    for(var liquid:Vars.content.liquids()) check(data,mode,block.id,-1,liquid.id,10f);
                    floors++;
                }
                if(floors!=107) throw new AssertionError("Floor count="+floors);
            }
            Vars.state.rules.fire=true;
            for(var first:Vars.content.liquids()) for(var liquid:Vars.content.liquids()) {
                for(float amount:new float[]{0.5f,8f,180f}) check(data,6,33,first.id,liquid.id,amount);
            }
            if(data.read()!=-1) throw new AssertionError("Trailing spill cases");
        }
        System.out.println("OK liquid deposits floors=107 pairs=121 cases="+cases);
        cells(Path.of(args[0]));
    }
}
