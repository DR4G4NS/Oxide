import arc.Core;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Items;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.logic.*;
import mindustry.type.UnitType;
import mindustry.world.Block;
import mindustry.world.blocks.payloads.*;
import mindustry.world.blocks.payloads.PayloadBlock.PayloadBlockBuild;
import mindustry.world.blocks.payloads.PayloadConveyor.PayloadConveyorBuild;
import mindustry.world.blocks.payloads.PayloadDeconstructor.PayloadDeconstructorBuild;

/** Typed SenseI results on loose, stored and in-process cargo. */
public final class CheckCargoSensors {
    static float encode(LVar v) {
        if(!v.isobj)return (float)v.numval;
        if(v.obj()==null)return Float.NaN;
        if(v.obj() instanceof UnitType type)return 2000f+type.id;
        if(v.obj() instanceof Block block)return 1000f+block.id;
        throw new AssertionError(v.obj());
    }

    // PayloadBlock stores a public generic slot. The fixture keeps unit
    // blocks restricted to unit payloads, including the empty case.
    @SuppressWarnings("unchecked")
    static void load(Building b,int mode) {
        Payload p=switch(mode) {
            case 0 -> null;
            case 1,3 -> new UnitPayload(Vars.content.unit(38).create(Team.sharded));
            default -> new BuildPayload(Vars.content.block(216),Team.sharded);
        };
        if(b.items!=null)b.items.add(Items.copper,5);
        if(b.getPayloads()!=null){
            b.getPayloads().add(Vars.content.unit(38),2);
            b.getPayloads().add(Vars.content.block(216),3);
        }
        if(mode>=3){
            var machine=(PayloadDeconstructorBuild)b;
            machine.deconstructing=p;
            machine.progress=0.375f;
            machine.accum=new float[p.requirements().length];
            java.util.Arrays.fill(machine.accum,0.5f);
        }
        else if(b instanceof PayloadConveyorBuild belt)belt.item=p;
        else ((PayloadBlockBuild<Payload>)b).payload=p;
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        Vars.emptyTile=Vars.world.tile(0,0);
        var exec=CheckLogicControl.executor(null);
        exec.privileged=true;
        Object[] fields={LAccess.payloadCount,LAccess.payloadType,Vars.content.unit(38),
            Vars.content.unit(39),Vars.content.block(216),Vars.content.block(217),Items.copper};
        int errors=0,steps=0,empty=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"cargo-sensors.bin"))))) {
            for(int i=0;i<86;i++){
                var block=Vars.content.block(in.readShort());
                int mode=in.readUnsignedByte();
                var b=block.newBuilding().create(block,Team.sharded);
                b.tile=Vars.world.tile(12,12);
                load(b,mode);
                for(var field:fields){
                    var result=new LVar("value");
                    new LExecutor.SenseI(CheckLogicControl.obj(b),result,CheckLogicControl.obj(field)).run(exec);
                    float expected=in.readFloat(),actual=encode(result);
                    if(Float.isNaN(actual))empty++;
                    if(Float.compare(expected,actual)!=0 && errors++<12)
                        System.err.println(block+" mode="+mode+" "+field+" Rust="+expected+" JAR="+actual);
                    steps++;
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing cargo sensors");
        }
        if(errors!=0)throw new AssertionError("mismatches "+errors);
        CheckLogicBuildingTake.check(Path.of(args[0]));
        System.out.println("OK cargo sensors build="+Version.buildString()+" cases=86 readings="+steps+" nulls="+empty);
    }
}
