import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.List;
import mindustry.Vars;
import mindustry.content.Items;
import mindustry.core.Version;
import mindustry.game.SectorInfo;
import mindustry.io.JsonIO;
import mindustry.type.*;

/** Run SectorInfo's persisted and transient statistics through the real
 * settings writer, across travel, cold starts and full window rollover. */
public final class CheckFreightRestore {
    static int tick;
    static int observations;

    static void compare(DataInputStream src, Sector sector, Item item, String field, float jar) throws IOException {
        float rust = src.readFloat();
        if (Float.floatToIntBits(rust) != Float.floatToIntBits(jar))
            throw new AssertionError("tick " + tick + " sector=" + sector.id + " item=" + item + " " + field
                                     + " Rust=" + rust + " JAR=" + jar);
        observations++;
    }

    public static void main(String[] args) throws Exception {
        var folder = Path.of(args[0]);
        CheckRoundState.init(folder);
        Core.settings.setJson(JsonIO.json);
        CheckShipping.init();
        Sector live = CheckShipping.live, west = CheckShipping.west, east = CheckShipping.east;
        var donor = new SectorInfo.ExportStat();
        donor.mean = 1.875f;
        east.info.export.put(Items.copper, donor);
        east.info.destination = live;
        live.info.destination = west;
        var active = live;
        var sectors = List.of(live, west, east);
        int cold = 0, changes = 0;
        var path = folder.resolve("freight-rates.bin");
        try (var src = new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))) {
            for (tick = 1; tick <= 5400; tick++) {
                switch (tick) {
                    case 116, 174, 422, 561, 901, 955, 1875, 1935 -> {
                        active.saveInfo();
                        active = active == live ? west : live;
                        Vars.state.rules.sector = active;
                        active.info.refreshImportRates(active.planet);
                        changes++;
                    }
                    case 733, 1421 -> {
                        // SectorInfo.prepare clears exports on an unpowered launch sector.
                        if (tick == 1421) active.info.export.clear();
                        for (Sector s : sectors) s.saveInfo();
                        for (Sector s : sectors) s.loadInfo();
                        Time.time = 0;
                        Time.setInternalTime(0);
                        cold++;
                    }
                }
                active.info.update();
                Time.time++;
                Time.setInternalTime(Time.time);
                if (tick % 31 == 1) {
                    var info = active.info;
                    info.handleCoreItem(Items.copper, 21);
                    info.handleProduction(Items.copper, 9);
                    info.handleCoreItem(Items.lead, -7);
                    info.handleProduction(Items.lead, 5);
                    info.handleItemExport(Items.copper, 15);
                    info.handleItemExport(Items.lead, 6);
                    info.handleItemImport(Items.copper, 19);
                    info.handleItemImport(Items.lead, 3);
                }
                if (tick % 101 == 0)
                    active.info.importCooldownTimers.put(Items.copper, (tick % 32) / 32f);
                for (Sector s : List.of(live, west)) {
                    var f = s.info;
                    for (Item item : List.of(Items.copper, Items.lead)) {
                        int index = 0;
                        for (var table : List.of(f.production, f.rawProduction, f.export, f.imports)) {
                            var rate = table.get(item);
                            compare(src, s, item, "rate" + index++, rate == null ? 0f : rate.mean);
                        }
                        compare(src, s, item, "cooldown", f.importCooldownTimers.get(item, 0f));
                    }
                }
            }
            if (src.read() != -1) throw new AssertionError("trailing statistics");
        }
        System.out.println("OK freight restore build=" + Version.buildString() + " ticks=5400 switches=" + changes
                           + " cold=" + cold + " observations=" + observations);
    }
}
