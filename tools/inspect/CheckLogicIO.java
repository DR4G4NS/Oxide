import arc.struct.LongSeq;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.logic.*;
import mindustry.world.blocks.logic.CanvasBlock.CanvasBuild;
import mindustry.world.blocks.logic.LogicDisplay.LogicDisplayBuild;

/** Compare headless LReadable and LWritable buildings plus save-reader alignment. */
public final class CheckLogicIO {
    static Building place(int id) {
        var tile = Vars.world.tile(14,14);
        tile.setBlock(Vars.content.block(id),Team.sharded,0);
        return tile.build;
    }
    static void equal(DataInputStream in,int actual,String context) throws IOException {
        int expected=in.readInt();
        if (expected!=actual) throw new AssertionError(context+" Oxide="+expected+" JAR="+actual);
    }
    static int read(LExecutor exec,Building build,int index) {
        var out=CheckLogicControl.obj(null);
        new LExecutor.ReadI(CheckLogicControl.obj(build),CheckLogicControl.num(index),out).run(exec);
        return out.isobj ? -1 : out.numi();
    }
    static byte[] bytes(DataInputStream in) throws IOException {
        return in.readNBytes(in.readInt());
    }
    static void restore(Building t,byte[] bytes,boolean sync) throws IOException {
        var source=new DataInputStream(new ByteArrayInputStream(bytes));
        if (sync) t.readSync(Reads.get(source),t.version());
        else t.read(Reads.get(source),t.version());
        if (source.read()!=-1) throw new AssertionError("trailing data in "+t.block);
    }
    static void compare(Building t,byte[] raw) throws IOException {
        var out=new ByteArrayOutputStream();
        t.write(Writes.get(new DataOutputStream(out)));
        int difference=Arrays.mismatch(raw,out.toByteArray());
        if (difference>=0) throw new AssertionError(t.block.name+" save byte "+difference);
    }
    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        arc.Core.files = new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        Vars.state.rules.allowEditWorldProcessors=true;
        var exec=CheckLogicControl.executor(null);
        try (var data=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"logic-io.bin"))))) {
            for (int id : new int[]{440,441}) {
                var build=(CanvasBuild)place(id);
                int side=(int)build.sense(LAccess.displayWidth);
                equal(data,side,"width");
                equal(data,(int)build.sense(LAccess.displayHeight),"height");
                for (int tick=0;tick<480;++tick) {
                    int address=switch (tick%23) {
                        case 0 -> -1;
                        case 1 -> side*side;
                        case 2 -> side*side-1;
                        default -> tick*37%(side*side);
                    };
                    build.team=tick%7<3 ? Team.crux : Team.sharded;
                    exec.privileged=tick%3==0;
                    new LExecutor.WriteI(CheckLogicControl.obj(build),CheckLogicControl.num(address),
                        CheckLogicControl.num(tick%19-1)).run(exec);
                    equal(data,read(exec,build,address),"canvas "+id+" tick "+tick);
                    if ((tick+1)%60==0) {
                        byte[] raw=bytes(data);
                        compare(build,raw);
                        if (tick==359) restore(build,raw,false);
                    }
                }
            }
            exec.privileged=false;
            for (int id : new int[]{430,442,445}) {
                var build=place(id);
                build.team=Team.crux;
                build.configured(null,data.readUTF());
                compare(build,bytes(data));
                equal(data,(int)build.sense(LAccess.bufferSize),"text length");
                for (int i=-1;i<75;i++) equal(data,read(exec,build,i),"character "+i);
            }
            for (int id : new int[]{437,438,439}) {
                var display=(LogicDisplayBuild)place(id);
                byte[] transform=bytes(data);
                restore(display,transform,false);
                compare(display,transform);
                var asm=LAssembler.assemble(data.readUTF(),false);
                asm.putConst("screen",display);
                var processor=new LExecutor();
                processor.team=Team.sharded;
                processor.load(asm);
                for(int tick=1;tick<=480;tick++){
                    display.update();
                    for(int j=0;j<4;j++)processor.runOnce();
                    equal(data,(int)display.sense(LAccess.operations),"flush count");
                    equal(data,processor.textBuffer.length(),"retained text");
                    equal(data,(int)display.sense(LAccess.bufferSize),"headless display");
                    if(tick==360){
                        var frame=bytes(data);
                        var out=new ByteArrayOutputStream();
                        display.writeSync(Writes.get(new DataOutputStream(out)));
                        if(!Arrays.equals(frame,out.toByteArray()))
                            throw new AssertionError(id+" sync "+java.util.HexFormat.of().formatHex(frame)+" vs "+java.util.HexFormat.of().formatHex(out.toByteArray()));
                        restore(display,frame,true);
                    }
                }
                for(int n:new int[]{3,256,256,256,256,3,0}){
                    var commands=new LongSeq();
                    for(int j=0;j<n;j++)commands.add(1);
                    display.draw(commands);
                    equal(data,(int)display.sense(LAccess.operations),"full display");
                    equal(data,(int)display.sense(LAccess.bufferSize),"capped buffer");
                }
                for (var access : new LAccess[]{LAccess.displayWidth,LAccess.displayHeight,LAccess.bufferSize}) {
                    equal(data,(int)display.sense(access),id+" "+access);
                }
            }
            for (int id : new int[]{431,446}) {
                var b=place(id);
                restore(b,bytes(data),true);
                if (b.enabled) throw new AssertionError("switch enabled");
            }
            if (data.read()!=-1) throw new AssertionError("trailing I/O data");
        }
        System.out.println("OK logic I/O build="+Version.buildString()+" pixels=960 text=228 displays=3 switches=2 ticks=1440 snapshots=3");
    }
}
