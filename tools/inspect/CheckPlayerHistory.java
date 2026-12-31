import arc.Core;
import arc.Settings;
import arc.struct.ObjectSet;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.io.TypeIO;
import mindustry.net.Administration;
import mindustry.net.Administration.PlayerInfo;
import mindustry.net.Administration.TraceInfo;

/** Check the persisted console queries and the limited history in admin RPCs. */
public final class CheckPlayerHistory {
    static void equal(String key, Object actual, Object expected) {
        if (!Objects.equals(actual, expected)) {
            throw new AssertionError(key + " Rust=" + actual + " JAR=" + expected);
        }
    }

    static List<String> read(DataInputStream in) throws IOException {
        int size = in.readInt();
        var result = new ArrayList<String>();
        for (int i = 0; i < size; i++) result.add(in.readUTF());
        return result;
    }

    static List<String> ids(ObjectSet<PlayerInfo> matches) {
        var values = new ArrayList<String>();
        for (var info : matches) values.add(info.id);
        Collections.sort(values);
        return values;
    }

    public static void main(String[] args) throws Exception {
        Vars.headless = true;
        Core.settings = new Settings();
        Version.init();
        mindustry.gen.Groups.init();
        var admin = new Administration();
        var path = Path.of(args[0], "players-" + Version.buildString() + ".bin");
        int joins, kicks, queries, profiles, names = 0, bytes = 0;
        try (var in = new DataInputStream(Files.newInputStream(path))) {
            joins = in.readInt();
            for (int j = 0; j < joins; j++) admin.updatePlayerJoined(in.readUTF(), in.readUTF(), in.readUTF());
            kicks = in.readInt();
            for (int k = 0; k < kicks; k++) {
                var id = in.readUTF();
                admin.handleKicked(id, admin.getInfo(id).lastIP, 1000L * in.readInt());
            }
            profiles = in.readInt();
            for (int p = 0; p < profiles; p++) {
                var id = in.readUTF();
                var record = admin.getInfo(id);
                equal(id, in.readUTF(), record.lastIP);
                equal(id, in.readUTF(), record.lastName);
                equal(id, in.readUTF(), record.plainLastName());
                String[] ips = record.ips.toArray(String.class);
                String[] aliases = record.names.toArray(String.class);
                equal(id + " IPs", read(in), Arrays.asList(ips));
                equal(id + " names", read(in), Arrays.asList(aliases));
                names += aliases.length;
                var expected = new TraceInfo(record.lastIP, id, "es", false, !id.equals("miner"),
                    record.timesJoined, record.timesKicked, ips, aliases);
                var out = new ByteArrayOutputStream();
                TypeIO.writeTraceInfo(new Writes(new DataOutputStream(out)), expected);
                byte[] trace = in.readNBytes(in.readInt());
                if (!Arrays.equals(trace, out.toByteArray())) throw new AssertionError("TraceInfo " + id);
                var body = new DataInputStream(new ByteArrayInputStream(trace));
                var decoded = TypeIO.readTraceInfo(new Reads(body));
                equal(id + " trailing bytes", body.available(), 0);
                equal(id + " joins", decoded.timesJoined, record.timesJoined);
                equal(id + " kicks", decoded.timesKicked, record.timesKicked);
                bytes += trace.length;
            }
            queries = in.readInt();
            for (int q = 0; q < queries; q++) {
                var query = in.readUTF();
                equal("info " + query, read(in), ids(admin.findByName(query)));
                equal("search " + query, read(in), ids(admin.searchNames(query)));
            }
            int actions = in.readInt();
            equal("ban operations", actions, 8);
            for (int step = 0; step < actions; step++) {
                int action = in.readUnsignedByte();
                String key = in.readUTF();
                switch (action) {
                    case 0 -> admin.banPlayerIP(key);
                    case 1 -> admin.unbanPlayerID(key);
                    case 2 -> admin.banPlayerID(key);
                    case 3 -> admin.unbanPlayerIP(key);
                    default -> throw new AssertionError(action);
                }
                List<String> ids = new ArrayList<>();
                for (var record : admin.getBanned()) ids.add(record.id);
                Collections.sort(ids);
                var addresses = new ArrayList<String>();
                for (var address : admin.getBannedIPs()) addresses.add(address);
                Collections.sort(addresses);
                equal("banned IDs " + step, read(in), ids);
                equal("banned addresses " + step, read(in), addresses);
                for (String address : List.of("192.0.2.18", "198.51.100.2", "203.0.113.1", "2001:db8::1")) {
                    equal(address + " step " + step, in.readBoolean(), admin.isIPBanned(address));
                }
            }
            for (int i = 0; i < 12; i++) {
                equal("distinct IDs " + i, in.readBoolean(), admin.checkUuidChanges("198.51.100.23", "peer-" + i));
            }
            if (in.read() != -1) throw new AssertionError("bytes after admission trace");
        }
        System.out.println("OK player history build=" + Version.buildString()
            + " joins=" + joins + " kicks=" + kicks + " profiles=" + profiles
            + " names=" + names + " queries=" + queries * 2 + " bytes=" + bytes);
    }
}
