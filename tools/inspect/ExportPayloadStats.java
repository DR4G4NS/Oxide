import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.world.blocks.payloads.*;

/** Initialized parameters shared by payload entry, movement and consumption. */
public final class ExportPayloadStats {
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state=new GameState();
        Vars.content.init();
        int index=0;
        System.out.println("# id block speed rotate_speed rotate payload_limit move_time move_force push_units invert load_time item_rate liquid_rate power_rate power_dynamic offload_speed build_speed min_size maximum_size deconstruct_speed dump_rate item_buffer base_power accepts_payload outputs_payload");
        for(var b:Vars.content.blocks()){
            if(!(b instanceof PayloadConveyor || b instanceof PayloadBlock))continue;
            float speed=0,rotation=0,limit=b.size,move=0,force=0,time=0,liquids=0,power=0,build=0,deconstruct=0;
            float basePower=0;
            boolean push=false,invert=false,dynamic=false;
            int items=0,offload=0,min=0,max=0,dump=0,buffer=0;
            if(b instanceof PayloadBlock x){speed=x.payloadSpeed;rotation=x.payloadRotateSpeed;}
            if(b instanceof PayloadConveyor x){move=x.moveTime;limit=x.payloadLimit;force=x.moveForce;push=x.pushUnits;}
            if(b instanceof PayloadRouter x)invert=x.invert;
            if(b instanceof PayloadMassDriver x)limit=x.maxPayloadSize;
            if(b instanceof PayloadLoader x){
                if(b.consPower!=null){
                    var team=mindustry.game.Team.sharded;
                    var holder=(PayloadLoader.PayloadLoaderBuild)b.newBuilding().create(b,team);
                    holder.payload=new BuildPayload(mindustry.content.Blocks.copperWall,team);
                    basePower=b.consPower.requestedPower(holder);
                }
                time=x.loadTime;items=x.itemsLoaded;liquids=x.liquidsLoaded;limit=x.maxBlockSize;power=x.maxPowerConsumption;dynamic=x.loadPowerDynamic;
            }
            if(b instanceof PayloadUnloader x){offload=x.offloadSpeed;power=x.maxPowerUnload;}
            if(b instanceof Constructor x){build=x.buildSpeed;min=x.minBlockSize;max=x.maxBlockSize;}
            if(b instanceof PayloadDeconstructor x){limit=x.maxPayloadSize;deconstruct=x.deconstructSpeed;dump=x.dumpRate;buffer=x.itemBuffer;}
            System.out.println(index+++"\t"+b.id+"\t"+speed+"\t"+rotation+"\t"+b.rotate+"\t"+limit+"\t"+move+"\t"+force+"\t"+push+"\t"+invert+"\t"+time+
                "\t"+items+"\t"+liquids+"\t"+power+"\t"+dynamic+"\t"+offload+"\t"+build+"\t"+min+"\t"+max+"\t"+deconstruct+"\t"+dump+"\t"+buffer+"\t"+basePower+"\t"+b.acceptsPayload+"\t"+b.outputsPayload);
        }
    }
}
