import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.entities.Puddles;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Advance destruction callbacks without moving or ticking the targets. */
public final class CheckBuildingDeath {
    static void prepare(int mode) {
        for(Tile t:Vars.world.tiles) {
            Vars.world.tiles.setPuddle(t.array(),null);
            Vars.world.tiles.setFire(t.array(),null);
        }
        CheckDeath.kill(CheckDeath.setup(0));
        Tile tile=Vars.world.tile(16,16);
        tile.setBlock(mode<6?Blocks.container:mode<10?Blocks.liquidContainer:Blocks.battery,Team.sharded);
        Building b=tile.build;
        switch(mode) {
            case 1 -> b.items.add(Items.blastCompound,10);
            case 2 -> b.items.add(Items.sporePod,25);
            case 3 -> b.items.add(Items.pyratite,20);
            case 4 -> b.items.add(Items.surgeAlloy,20);
            case 5 -> {
                b.items.add(Items.coal,5);
                b.items.add(Items.surgeAlloy,4);
                b.items.add(Items.blastCompound,10);
                b.items.add(Items.pyratite,8);
            }
            case 6,7,8,9 -> b.liquids.add(Vars.content.liquid(new int[]{0,2,3,8}[mode-6]),30f);
            case 10 -> b.power.status=0.4f;
            case 11 -> b.power.status=1f;
        }
        Mathf.rand.setSeed(1111);
        b.kill();
        if(tile.build!=null || !b.dead) throw new AssertionError("Building not removed");
    }

    static void checkPuddles(DataInputStream data) throws IOException {
        var pools=new ArrayList<Puddle>();
        for(Tile tile:Vars.world.tiles) {
            var p=Puddles.get(tile);
            if(p!=null) pools.add(p);
        }
        pools.sort(Comparator.comparingInt(p->p.tile.pos()));
        int count=data.readInt();
        CheckDeath.near("spill count",count,pools.size(),0f);
        for(int i=0;i<count;i++) {
            if(i>=pools.size()){data.skipNBytes(14);continue;}
            var p=pools.get(i);
            CheckDeath.near("position",data.readInt(),p.tile.pos(),0f);
            CheckDeath.near("liquid",data.readShort(),p.liquid.id,0f);
            CheckDeath.near("amount",data.readFloat(),p.amount,0f);
            CheckDeath.near("incoming",data.readFloat(),p.accepting,0f);
        }
    }

    public static void main(String[] args) throws IOException {
        CheckDeath.init();
        try(var data=new DataInputStream(Files.newInputStream(Path.of(args[0],"build-death.bin")))){
            for(boolean enabled:new boolean[]{true,false}){
                Vars.state.rules.damageExplosions=enabled;
                for(int mode=0;mode<12;mode++){
                    prepare(mode);
                    for(int tick=1;tick<=24;tick++){
                        CheckDeath.where="explosions="+enabled+" mode="+mode+" tick="+tick;
                        Time.update();
                        CheckDeath.sample(data);
                        checkPuddles(data);
                    }
                }
            }
            if(data.read()!=-1) throw new AssertionError("Trailing building data");
        }
        if(CheckDeath.mismatches!=0) throw new AssertionError("Differences="+CheckDeath.mismatches);
        System.out.println("OK building destruction cases=24 ticks=24 projectiles="+CheckDeath.total);
    }
}
