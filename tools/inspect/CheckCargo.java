import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.world.blocks.defense.turrets.ItemTurret.ItemTurretBuild;
import mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild;

/** Exercise the stack API separately from the single-item transport path. */
public final class CheckCargo {
    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        int count=0;
        var failures=new TreeMap<Integer,String>();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"stacks.bin"))))){
            for(var block:Vars.content.blocks()){
                if(!block.hasBuilding() || (block.id>=339 && block.id<=344))continue;
                int rotations=block.id>=272 && block.id<=280?4:1;
                for(int rotation=0;rotation<rotations;rotation++){
                    for(var item:Vars.content.items()){
                        if(in.readShort()!=block.id || in.readUnsignedByte()!=rotation || in.readShort()!=item.id)
                            throw new AssertionError("building order "+block+" / "+item);
                        var t=block.newBuilding().create(block,Team.sharded);
                        t.rotation=rotation;
                        t.tile=Vars.world.tile(16,16);
                        t.set(128,128);
                        if(t instanceof UnitFactoryBuild factory)factory.created();
                        int step=0;
                        for(int n:new int[]{20000,-3,1,4}){
                            var material=step==2?Vars.content.item((item.id+1)%22):item;
                            int accepted=0;
                            if(t.items!=null){
                                if(n<0){
                                    accepted=t.removeStack(material,-n);
                                }else{
                                    accepted=t.acceptStack(material,n,null);
                                    if(accepted>0)t.handleStack(material,accepted,null);
                                }
                            }
                            int total=t.items==null?0:t.items.total();
                            int ammo=t instanceof ItemTurretBuild gun?gun.totalAmmo:0;
                            int take=in.readInt(),after=in.readInt(),rounds=in.readInt();
                            if(take!=accepted || after!=total || rounds!=ammo){
                                failures.putIfAbsent((int)block.id,block+" rotation="+rotation+" item="+item+" operation="+step+
                                    " Oxide="+take+"/"+after+"/"+rounds+" JAR="+accepted+"/"+total+"/"+ammo);
                            }
                            step++;
                            count++;
                        }
                    }
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing fixture");
        }
        if(!failures.isEmpty()){
            for(var details:failures.values())System.err.println(details);
            throw new AssertionError("stack API mismatch for "+failures.size()+" blocks");
        }
        System.out.println("OK stacks build="+Version.buildString()+" operations="+count);
    }
}
