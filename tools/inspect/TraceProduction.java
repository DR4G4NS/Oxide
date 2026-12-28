import arc.Events;
import java.io.DataInputStream;
import java.util.ArrayList;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.ctype.UnlockableContent;
import mindustry.game.EventType.UnlockEvent;
import mindustry.type.*;

/** Compare raw sector totals and the exact tick and order of discoveries
 * alongside each existing sensor and building synchronization trace. */
final class TraceProduction {
    private static final ArrayList<UnlockableContent> events = new ArrayList<>();
    private static int ticks, units, discoveries;
    private final CheckCampaign.Deltas delta;
    private final int[] totals = new int[Vars.content.items().size];

    static {
        Events.on(UnlockEvent.class, event -> {
            if (event.content instanceof Item || event.content instanceof Liquid) events.add(event.content);
        });
    }

    TraceProduction() throws ReflectiveOperationException {
        delta = new CheckCampaign.Deltas(Planets.serpulo.sectors.get(170));
        for (var item : Vars.content.items()) item.clearUnlock();
        for (var liquid : Vars.content.liquids()) liquid.clearUnlock();
        events.clear();
    }

    void compare(DataInputStream in, String label) throws Exception {
        int next = in.readUnsignedByte();
        var actual = (int[])delta.raw.get(delta.info);
        for (int id = 0; id < totals.length; id++) {
            int previous = totals[id];
            if (id == next) {
                totals[id] = in.readInt();
                next = in.readUnsignedByte();
            }
            int expected = actual == null ? 0 : actual[id];
            if (totals[id] != expected) throw new AssertionError(label + " production " + Vars.content.item(id)
                + " Rust=" + totals[id] + " JAR=" + expected);
            units += expected - previous;
        }
        if (next != 255) throw new AssertionError(label + " invalid item index " + next);
        int count = in.readUnsignedByte();
        if (count != events.size()) throw new AssertionError(label + " discoveries Rust=" + count + " JAR=" + events);
        for (var content : events) {
            int kind = in.readUnsignedByte(), id = in.readShort();
            if (content.getContentType().ordinal() != kind || content.id != id)
                throw new AssertionError(label + " discovery Rust=" + kind + "/" + id + " JAR=" + content);
            discoveries++;
        }
        events.clear();
        ticks++;
    }

    static void report() {
        System.out.println("OK production ticks=" + ticks + " units=" + units + " discoveries=" + discoveries);
    }
}
