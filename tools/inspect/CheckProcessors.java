import arc.Core;
import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import java.util.zip.InflaterInputStream;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.logic.*;
import mindustry.world.blocks.logic.LogicBlock.*;
import mindustry.world.blocks.logic.MemoryBlock.MemoryBuild;

/** Compare processor state and a linked memory cell on every tick, including a load on tick 360. */
public final class CheckProcessors {
    static byte[][] split(byte[] bytes) throws IOException {
        var in = new DataInputStream(new ByteArrayInputStream(bytes));
        byte[] compressed = in.readNBytes(in.readInt());
        var code = new InflaterInputStream(new ByteArrayInputStream(compressed));
        return new byte[][]{code.readAllBytes(), in.readAllBytes()};
    }

    static String variables(byte[] bytes) throws IOException {
        var in = new DataInputStream(new ByteArrayInputStream(bytes));
        int size = in.readInt();
        var names = new ArrayList<String>();
        for (int i=0; i<size; ++i) {
            names.add(in.readUTF()+"="+mindustry.io.TypeIO.readObject(Reads.get(in)));
        }
        return names + " tail " + HexFormat.of().formatHex(in.readAllBytes());
    }

    static void compare(String context, byte[] rust, LogicBuild build) throws IOException {
        var out = new ByteArrayOutputStream();
        build.write(Writes.get(new DataOutputStream(out)));
        var expected = split(rust);
        var actual = split(out.toByteArray());
        if (!Arrays.equals(expected[0],actual[0])) throw new AssertionError(context+" code/links");
        if (!Arrays.equals(expected[1],actual[1])) {
            throw new AssertionError(context+" @"+Arrays.mismatch(expected[1], actual[1])
                +"\nOxide "+variables(expected[1])+"\nJAR   "+variables(actual[1]));
        }
    }

    static void checkSync(Path path) throws Exception {
        try (var data = new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))) {
            for(int scenario=0;scenario<2;scenario++){
                var tile = Vars.world.tile(10,10);
                tile.setBlock(Blocks.air);
                tile.setBlock(Blocks.worldProcessor,Team.sharded,0);
                var build = (LogicBuild)tile.build;
                build.updateCode(data.readUTF());
                var expected = new Object[]{1.5, "ácido😀", Items.lead, build};
                int i = 0;
                for (String name : new String[]{"amount","title","material","owner"}) {
                    byte[] raw = data.readNBytes(data.readInt());
                    var packet = new mindustry.gen.SyncVariableCallPacket();
                    var input = new DataInputStream(new ByteArrayInputStream(raw));
                    packet.read(Reads.get(input),raw.length);
                    packet.handled();
                    var var = build.executor.optionalVar(name);
                    if (input.read()!=-1 || packet.building!=build || var==null || var.id!=packet.variable)
                        throw new AssertionError("invalid SyncVariable " + name);
                    packet.handleClient();
                    Object actual = var.isobj ? var.objval : var.numval;
                    if (!Objects.equals(actual,expected[i++])) throw new AssertionError(name+" decoded as "+actual);
                }
            }
            if (data.read()!=-1) throw new AssertionError("extra sync variables");
        }
    }

    static int checkStatuses(Path path)throws Exception{
        int count=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            while(in.available()>0){
                var source=in.readUTF();
                var asm=LAssembler.assemble(source,in.readBoolean());
                var u=UnitTypes.dagger.create(Team.sharded);
                if(in.readBoolean())u.apply(StatusEffects.wet,500f);
                asm.putConst("body",u);
                var exec=new LExecutor();
                exec.load(asm);
                for(int i=0;i<3;i++)exec.runOnce();
                var time=u.getDuration(StatusEffects.wet);
                var rust=in.readFloat();
                if(rust!=time)throw new AssertionError(source+" wet duration "+rust+" vs "+time);
                count++;
            }
        }
        return count;
    }

    static int checkSlots(Path path)throws Exception{
        int count=0, failures=0;
        var messages=new HashSet<String>();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            while(in.available()>0){
                String src=in.readUTF();
                boolean world=in.readBoolean();
                Vars.state.rules.allowLogicData=in.readBoolean();
                var asm=LAssembler.assemble(src,world);
                var exec=new LExecutor();
                exec.load(asm);
                int steps=in.readInt();
                int n=in.readInt();
                var pool=new ArrayList<String>();
                for(int i=0;i<n;i++)pool.add(in.readUTF());
                var actual=Arrays.stream(exec.vars).map(v->v.name).toList();
                if(steps!=exec.instructions.length || !pool.equals(actual)){
                    failures++;
                    String line=src.split("\n")[1];
                    if(messages.add(line))System.err.println(line+" world="+world+" Rust="+pool+" JAR="+actual+" steps="+steps+"/"+exec.instructions.length);
                }
                count++;
            }
        }
        if(failures!=0)throw new AssertionError("processor slot mismatches "+failures);
        return count;
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        Core.files = new arc.mock.MockFiles();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        try (var data = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0], "logic-processors.bin"))))) {
            String program = data.readUTF();
            for (int id : new int[]{432,433,434,443}) {
                var dst = Vars.world.tile(14,14);
                dst.setBlock(Blocks.air);
                dst.setBlock(Blocks.memoryCell, Team.sharded, 0);
                var cell = (MemoryBuild)dst.build;
                var tile = Vars.world.tile(10,10);
                tile.setBlock(Vars.content.block(id), Team.sharded, 0);
                var build = (LogicBuild)tile.build;
                build.links.add(new LogicLink(14,14,"cell1",true));
                build.updateCode(program);
                build.tag = "Áλ";
                build.iconTag = 0xf07e;
                if (build.executor.instructions.length != 15) throw new AssertionError("program failed to assemble "+build.code);
                for (int tick=0; tick<480; ++tick) {
                    Time.time = tick;
                    if (id == 434 && tick%100 == 0) build.liquids.set(Liquids.cryofluid,7.02f);
                    build.enabled = tick < 98 || tick >= 111;
                    Vars.state.rules.disableWorldProcessors = tick >= 174 && tick < 191;
                    Vars.state.rules.worldProcessorPlayerLink = tick < 220 || tick >= 241;
                    build.updateConsumption();
                    build.updateTile();
                    String context = build.block.name+" tick="+tick;
                    byte[] bytes = data.readNBytes(data.readInt());
                    compare(context,bytes,build);
                    float amount = id==434 ? build.liquids.get(Liquids.cryofluid) : 0f;
                    float expected = data.readFloat();
                    if (Math.abs(amount-expected)>1e-6f) throw new AssertionError(context+" cryo "+expected+" vs "+amount);
                    var result = CheckLogicControl.obj(null);
                    cell.read(CheckLogicControl.num(5),result);
                    double before = data.readDouble();
                    if (result.num()!=before) throw new AssertionError(context+" cell "+before+" vs "+result.num());
                    if (tick==359) {
                        var in = new DataInputStream(new ByteArrayInputStream(bytes));
                        build.read(Reads.get(in),build.version());
                        if (in.read()!=-1) throw new AssertionError("unread processor data");
                        build.afterReadAll();
                    }
                }
            }
            if (data.read()!=-1) throw new AssertionError("extra processor data");
        }
        checkSync(Path.of(args[0],"logic-variables.bin"));
        int slots=checkSlots(Path.of(args[0],"logic-slots-"+Version.buildString()+".bin"));
        int statuses=checkStatuses(Path.of(args[0],"logic-status-"+Version.buildString()+".bin"));
        CheckStatementFields.check(Path.of(args[0]));
        System.out.println("OK logic processors build="+Version.buildString()+" ticks=1920 reloads=4 sync=8 slots="+slots+" statuses="+statuses);
    }
}
