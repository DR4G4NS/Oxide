import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.logic.*;
import mindustry.world.blocks.logic.MessageBlock.MessageBuild;

/** Observe PrintFlushI, DataOutput.writeUTF, player edits and LReadable after a reload. */
public final class CheckMessageUnits {
    public static void main(String[] args) throws Exception {
        Version.init();
        CheckLogicControl.init();
        arc.Core.files = new arc.mock.MockFiles();
        Vars.logicVars = new GlobalVars();
        Vars.logicVars.init();
        Vars.state.rules.allowEditWorldProcessors = true;
        int records = 0, reads = 0, split = 0;
        try (var data = new DataInputStream(new BufferedInputStream(
                Files.newInputStream(Path.of(args[0], "messages.bin"))))) {
            for (int id : new int[]{430, 442, 445}) {
                for (int rule = 0; rule < 3; rule++) {
                    for (int program = 0; program < 8; program++) {
                        var build = (MessageBuild)CheckLogicIO.place(id);
                        build.team = rule == 0 ? Team.sharded : Team.crux;
                        build.message.setLength(0);
                        var asm = LAssembler.assemble(data.readUTF(), false);
                        asm.putConst("target", build);
                        var processor = new LExecutor();
                        processor.team = Team.sharded;
                        processor.load(asm);
                        processor.privileged = rule == 2;
                        for (int i = 0; i < processor.instructions.length; i++) processor.runOnce();
                        if (processor.textBuffer.length() != 0) throw new AssertionError("uncleared print buffer");
                        byte[] nativeData = CheckLogicIO.bytes(data);
                        byte[] snapshot = CheckLogicIO.bytes(data);
                        CheckLogicIO.compare(build, nativeData);
                        String input = build.message.toString();
                        for (int step = 0; step < 4; step++) {
                            if (step == 1) CheckLogicIO.restore(build, snapshot, true);
                            if (step == 2) CheckLogicIO.restore(build, nativeData, false);
                            if (step == 3) build.configured(null, input);
                            CheckLogicIO.compare(build, CheckLogicIO.bytes(data));
                            int length = (int)build.sense(LAccess.bufferSize);
                            CheckLogicIO.equal(data, length, "message length " + records);
                            for (int i = -1; i <= length; i++) {
                                CheckLogicIO.equal(data, CheckLogicIO.read(processor, build, i), "read " + i);
                                reads++;
                            }
                            if (build.message.codePoints().anyMatch(c -> c >= 0xd800 && c <= 0xdfff)) split++;
                            records++;
                        }
                    }
                }
            }
            if (data.read() != -1) throw new AssertionError("trailing message data");
        }
        System.out.println("OK message units build=" + Version.buildString() + " writes=72 records=" +
            records + " reads=" + reads + " partial=" + split);
    }
}
