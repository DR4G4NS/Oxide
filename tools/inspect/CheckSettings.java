import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.logic.*;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;

/** Run the generated processor instructions and read the result through SenseI. */
public final class CheckSettings {
    static LExecutor exec;
    static int changes, rotations, colors, enable;
    static Building place(int id){
        Vars.world.resize(32,32).fill();
        var logic=Vars.world.tile(10,10);
        logic.setBlock(Vars.content.block(432),Team.sharded,0);
        exec.build=(LogicBuild)logic.build;
        var tile=Vars.world.tile(15,10);
        tile.setBlock(Vars.content.block(id),Team.sharded,0);
        if(!exec.build.validLink(tile.build))throw new AssertionError("unlinked "+id);
        return tile.build;
    }
    static void control(Building b,LAccess op,LVar arg){
        var z=CheckLogicControl.num(0);
        new LExecutor.ControlI(op,CheckLogicControl.obj(b),arg,z,z,z).run(exec);
    }
    static LVar read(Object target,LAccess op){
        var result=CheckLogicControl.num(0);
        new LExecutor.SenseI(CheckLogicControl.obj(target),result,CheckLogicControl.obj(op)).run(exec);
        return result;
    }
    static Object content(int kind,int id){
        return switch(kind){
            case 0->Vars.content.item(id);
            case 1->Vars.content.block(id);
            case 4->Vars.content.liquid(id);
            case 6->Vars.content.unit(id);
            case 15->Team.get(id);
            case 255->null;
            default->throw new AssertionError("kind "+kind);
        };
    }
    static void settings(DataInputStream in)throws Exception{
        for(var planet:new mindustry.type.Planet[]{Planets.serpulo,Planets.erekir,Planets.sun}){
            Vars.state.rules.planet=planet;
            Vars.state.rules.env=in.readInt();
            for(int n=0;n<21;n++){
                var b=place(in.readShort());
                for(int kind:new int[]{0,4,1,6,255}){
                    int count=switch(kind){
                        case 0->Vars.content.items().size;
                        case 1->Vars.content.blocks().size;
                        case 4->Vars.content.liquids().size;
                        case 6->Vars.content.units().size;
                        default->1;
                    };
                    for(int i=0;i<count;i++){
                        Object arg=content(kind,i);
                        control(b,LAccess.config,CheckLogicControl.obj(arg));
                        var v=read(b,LAccess.config);
                        int k=in.readUnsignedByte(),id=in.readShort();
                        if(!v.isobj||v.obj()!=content(k,id)){
                            throw new AssertionError(planet+" "+b.block+" arg="+arg+" Oxide="+k+"/"+id+" JAR="+v.obj());
                        }
                        changes++;
                    }
                }
            }
        }
    }
    static void directions(DataInputStream in)throws Exception{
        for(int id:new int[]{399,401,264,377}){
            var b=place(id);
            for(int j=0;j<14;j++){
                var arg=CheckLogicControl.num(in.readDouble());
                control(b,LAccess.config,arg);
                CheckLogicControl.equal(b.block+" dir="+arg.num(),in.readUnsignedByte(),read(b,LAccess.rotation).numi());
                rotations++;
            }
        }
    }
    static void colors(DataInputStream in)throws Exception{
        for(int id:new int[]{420,264}){
            var b=place(id);
            for(int j=0;j<256;j++){
                long value=Integer.toUnsignedLong(in.readInt());
                control(b,LAccess.color,CheckLogicControl.num(Double.longBitsToDouble(value)));
                long result=Double.doubleToRawLongBits(read(b,LAccess.color).num());
                CheckLogicControl.equal(b.block+" color "+value,in.readInt(),(int)result);
                colors++;
            }
        }
        for(int[] pair:new int[][]{{0,22},{1,447},{4,11},{15,256}}){
            for(int i=0;i<pair[1];i++){
                Object arg=content(pair[0],i);
                long result=Double.doubleToRawLongBits(read(arg,LAccess.color).num());
                if(in.readLong()!=result)throw new AssertionError("color "+arg);
                colors++;
            }
        }
    }
    static void enabled(DataInputStream in)throws Exception{
        for(int id:new int[]{228,229,239,431,264}){
            Time.clear();Time.time=0;Time.setInternalTime(0);
            var b=place(id);
            for(int tick=1;tick<=480;tick++){
                Time.time=tick;Time.setInternalTime(tick);
                var arg=CheckLogicControl.num(in.readDouble());
                control(b,LAccess.enabled,arg);
                boolean enabled=in.readBoolean(),sensor=in.readBoolean();
                if(enabled!=b.enabled || sensor!=read(b,LAccess.enabled).bool()){
                    throw new AssertionError(b.block+" tick="+tick+" Oxide="+enabled+"/"+sensor+" JAR="+b.enabled+"/"+read(b,LAccess.enabled).bool());
                }
                enable++;
            }
        }
    }
    static int commands;
    static void commands(DataInputStream in)throws Exception{
        for(int id=377;id<=392;id++){
            if(id==384||id==385)continue;
            var b=place(id);
            for(int i=0;i<=10;i++){
                b.configured(null,i==10?null:Vars.content.unitCommand(i));
                byte[] rust=in.readNBytes(in.readInt());
                var stream=new ByteArrayOutputStream();
                b.write(arc.util.io.Writes.get(new DataOutputStream(stream)));
                byte[] jar=stream.toByteArray();
                if(!java.util.Arrays.equals(rust,jar)){
                    var hex=java.util.HexFormat.of();
                    throw new AssertionError("command "+id+" "+i+" Oxide="+hex.formatHex(rust)+" JAR="+hex.formatHex(jar));
                }
                commands++;
            }
        }
    }
    static int trials, copies, mismatches;
    static void transfers(DataInputStream in) throws Exception {
        Building target = null;
        for (int id; (id = in.readShort()) != -1;) {
            int plan = in.readShort(), order = in.readUnsignedByte(), source = in.readShort();
            byte[] argument = in.readNBytes(in.readInt());
            Object arg;
            try (var input = new DataInputStream(new ByteArrayInputStream(argument))) {
                arg = mindustry.io.TypeIO.readObject(arc.util.io.Reads.get(input));
                if (input.read() != -1) throw new AssertionError("trailing argument");
            }
            if (target == null || target.block.id != id) target = place(id);
            if (target instanceof mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild factory) {
                factory.currentPlan = plan;
                factory.progress = 12.5f;
                factory.command = order == 255 ? null : Vars.content.unitCommand(order);
            } else {
                target.configured(null, new int[]{0, 0, 0, 16, Float.floatToIntBits(5.5f)});
            }

            Object value = arg;
            if (source != 0) {
                var tile = Vars.world.tile(23, 10);
                if (tile.block().id != source) tile.setBlock(Vars.content.block(source), Team.sharded, 0);
                tile.build.configured(null, arg);
                value = tile.build;
                copies++;
            }
            control(target, LAccess.config, CheckLogicControl.obj(value));
            byte[] rust = in.readNBytes(in.readInt());
            var stream = new ByteArrayOutputStream();
            target.write(arc.util.io.Writes.get(new DataOutputStream(stream)));
            byte[] jar = stream.toByteArray();
            if (!java.util.Arrays.equals(jar, rust)) {
                var hex = java.util.HexFormat.of();
                if (mismatches++ < 20) System.err.println("configuration " + id + " plan=" + plan
                    + " order=" + order + " from=" + source + " arg=" + arg
                    + " Oxide=" + hex.formatHex(rust) + " JAR=" + hex.formatHex(jar));
            }
            trials++;
        }
        if (mismatches != 0) throw new AssertionError(mismatches + " configuration differences in "
            + trials + " controls including " + copies + " building sources");
    }
    public static void main(String[] args)throws Exception{
        Version.init();CheckTerrain.init();
        Vars.state.set(mindustry.core.GameState.State.playing);
        Vars.state.rules.infiniteResources=true;
        exec=CheckLogicControl.executor(null);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"logic-settings.bin"))))){
            settings(in);directions(in);colors(in);enabled(in);commands(in);transfers(in);
            if(in.read()!=-1)throw new AssertionError("trailing settings data");
        }
        System.out.println("OK Logic control build="+Version.buildString()+" changes="+changes+" rotations="+rotations+" colors="+colors+" enabled="+enable+" commands="+commands+" controls="+trials+" copies="+copies);
    }
}
