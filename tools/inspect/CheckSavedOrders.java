import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.types.CommandAI;
import mindustry.ai.UnitCommand;
import mindustry.content.*;
import mindustry.gen.Groups;
import mindustry.io.*;

/** Read the original saved IDs, then compare the JAR's re-serialized controller and preview. */
final class CheckSavedOrders {
    static void compare(String context, DataInputStream input, byte[] jar, int size) throws IOException {
        if (size != jar.length) throw new AssertionError(context+" size Rust="+size+" JAR="+jar.length);
        int diff = Arrays.mismatch(input.readNBytes(size),jar);
        if (diff != -1) throw new AssertionError(context+" byte "+diff);
    }

    static void check(Path dir) throws Exception {
        int controllers=0, queues=0, previewed=0;
        var writer=SaveIO.getSaveWriter();
        try (var input=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("orders.bin"))))) {
            var reads=Reads.get(input);
            for (int h=0;h<2;h++) {
                writer.readContentHeader(input);
                try {
                    for(int n=input.readInt();n>0;n--) {
                        var ai=TypeIO.readController(reads,null);
                        var encoded=new ByteArrayOutputStream();
                        TypeIO.writeController(Writes.get(new DataOutputStream(encoded)),ai);
                        compare("controller "+controllers,input,encoded.toByteArray(),input.readUnsignedShort());
                        controllers++;
                    }
                } finally {
                    Vars.content.setTemporaryMapper(null);
                }
            }
            for(int n=input.readInt();n>0;n--) {
                var plans=TypeIO.readPlansQueue(reads);
                var encoded=new ByteArrayOutputStream();
                TypeIO.writePlansQueueNet(Writes.get(new DataOutputStream(encoded)),plans);
                compare("preview "+queues,input,encoded.toByteArray(),input.readInt());
                var in=new DataInputStream(new ByteArrayInputStream(encoded.toByteArray()));
                var seen=TypeIO.readPlansQueueNet(Reads.get(in));
                if (seen.size!=TypeIO.getMaxPlans(plans) || in.read()!=-1)
                    throw new AssertionError("incomplete preview "+queues);
                previewed+=seen.size;
                queues++;
            }
            if (input.read()!=-1) throw new AssertionError("trailing orders");
        }
        for (var file : new String[]{"orders.msav","orders-current.msav"}) {
            CheckWorldSave.load(dir.resolve(file));
            var u=Groups.unit.getByID(3_000_012);
            if (u==null || u.type!=UnitTypes.mega || !(u.controller() instanceof CommandAI ai) ||
                ai.command!=UnitCommand.mineCommand || u.plans.size!=1 ||
                u.plans.first().block!=Blocks.invertedSorter || u.plans.first().config!=Items.silicon)
                throw new AssertionError(file+" "+u+" "+(u==null?"":u.plans+" "+u.controller()));
            for(var stance:Vars.content.unitStances()) {
                if (ai.hasStance(stance)!=(stance.id==8 || stance.id==9))
                    throw new AssertionError(file+" stance "+stance);
            }
        }
        System.out.println("OK saved orders controllers="+controllers+" queues="+queues+
            " previewed="+previewed+" saves=2");
    }
}
