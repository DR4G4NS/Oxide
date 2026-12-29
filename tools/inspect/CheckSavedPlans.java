import arc.Core;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import java.util.zip.InflaterInputStream;
import mindustry.Vars;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.io.*;
import mindustry.io.versions.*;
import mindustry.gen.Groups;
import mindustry.net.NetworkIO;

/** Compare plans after the official reader has resolved content, positions and duplicate teams. */
public final class CheckSavedPlans {
    static int plans, configs, groups;

    static void compare(DataInputStream expected, String context) throws IOException {
        int count = expected.readInt();
        Set<Team> included = new HashSet<>();
        for (int i=0; i<count; i++) {
            Team team = Team.get(expected.readInt());
            var queue = team.data().plans;
            int n = expected.readInt();
            if (!included.add(team) || queue.size != n)
                throw new AssertionError(context+" team "+team+" Rust="+n+" JAR="+queue.size);
            groups++;
            for (var plan : queue) {
                var bytes = new ByteArrayOutputStream();
                try (var out = new DataOutputStream(bytes)) {
                    out.writeShort(plan.x);
                    out.writeShort(plan.y);
                    out.writeShort(plan.rotation);
                    out.writeShort(plan.block.id);
                    TypeIO.writeObject(new Writes(out), plan.config);
                }
                var encoded = bytes.toByteArray();
                var rust = expected.readNBytes(encoded.length);
                if (!Arrays.equals(rust, encoded))
                    throw new AssertionError(context+" "+team+" plan "+plan.x+","+plan.y+
                        " length="+encoded.length+" offset="+Arrays.mismatch(rust,encoded));
                plans++;
                if (plan.config != null) configs++;
            }
        }
        for (Team team : Team.all) {
            if (!included.contains(team) && team.data().plans.size != 0)
                throw new AssertionError(context+" missing team "+team);
        }
    }

    static void verifyWorld(Path dir, String name) throws IOException {
        try (var in = new DataInputStream(Files.newInputStream(dir.resolve("world-plans.bin")))) {
            compare(in, name);
            if (in.read() != -1) throw new AssertionError("trailing "+name);
        }
    }

    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]);
        Version.init();
        CheckWorldSave.setup(dir);
        var writer = SaveIO.getSaveWriter();
        var buffer = new ByteArrayOutputStream();
        writer.writeContentHeader(new DataOutputStream(buffer));
        int offset = Arrays.mismatch(Files.readAllBytes(dir.resolve("plans-header.bin")),buffer.toByteArray());
        if (offset != -1) throw new AssertionError("different registry at "+offset);
        int cases;
        try (var input = new DataInputStream(Files.newInputStream(dir.resolve("saved-plans.bin")))) {
            cases = input.readInt();
            for (int i=0; i<cases; i++) {
                for (Team team : Team.all) team.data().plans.clear();
                int version = input.readUnsignedByte();
                writer.readContentHeader(input);
                try {
                    if (version >= 1 && version <= 3) {
                        int before=Groups.all.size();
                        SaveVersion reader=switch(version){
                            case 1 -> new Save1();
                            case 2 -> new Save2();
                            default -> new Save3();
                        };
                        reader.readEntities(input, null);
                        if(Groups.all.size()!=before)throw new AssertionError("created obsolete v"+version+" entities");
                    }
                    else if (version == 11) writer.readTeamBlocks(input);
                    else throw new AssertionError("version "+version);
                } finally {
                    Vars.content.setTemporaryMapper(null);
                }
                compare(input, "v"+version+" case "+i);
            }
            if (input.read()!=-1) throw new AssertionError("trailing queue bytes");
        }
        CheckWorldSave.load(dir.resolve("plans.msav"));
        verifyWorld(dir,"MSAV");
        CheckSavedOrders.check(dir);
        CheckSavedBuildings.check(dir);
        Vars.netClient = new NetClient();
        Vars.net.setClientConnected();
        Vars.fogControl = new FogControl();
        Core.files = new arc.mock.MockFiles();
        loadWorld(dir.resolve("mapped-"+Version.buildString()+".net"));
        CheckSavedBuildings.verify("NetworkIO");
        System.out.println("OK saved buildings records="+CheckSavedBuildings.records+" worlds="+CheckSavedBuildings.worlds+" belts="+CheckSavedBuildings.belts);
        loadWorld(dir.resolve("plans.net"));
        verifyWorld(dir,"NetworkIO");
        System.out.println("OK saved plans build="+Version.buildString()+" cases="+cases+
            " groups="+groups+" plans="+plans+" configs="+configs+" saves=1 joins=1");
    }

    static void loadWorld(Path file) throws IOException {
        try (var stream = new InflaterInputStream(Files.newInputStream(file))) {
            var input = new ByteArrayInputStream(stream.readAllBytes());
            NetworkIO.loadWorld(input);
            if (input.available()!=0) throw new AssertionError("trailing world stream");
        }
    }
}
