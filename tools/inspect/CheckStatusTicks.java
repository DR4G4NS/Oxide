import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.core.Version;
import mindustry.ctype.ContentType;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.type.StatusEffect;
import mindustry.world.Tile;

/** Exercise StatusComp in actual unit updates, including transitions and fresh shields. */
public final class CheckStatusTicks {
    static final Map<String,Integer> differences = new LinkedHashMap<>();
    static String label;
    static int tick;

    static void mismatch(String field, Object rust, Object jar) {
        if (differences.merge(field,1,Integer::sum)<=3) {
            System.err.println(label+" tick="+tick+" "+field+" Oxide="+rust+" JAR="+jar);
        }
    }

    static void check(DataInputStream in,String field,float jar) throws IOException {
        float rust=in.readFloat();
        if (rust!=jar) mismatch(field,rust,jar);
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Vars.world.tiles.set(16,16,new Tile(16,16,Blocks.stone.id,0,0));
        int frames=0;
        try (var data = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"status-ticks.bin"))))) {
            for (int id : new int[]{0,3,35,38,49,58}) {
                var type=Vars.content.unit(id);
                for (int i=1;i<=22;i++) for (int j=1;j<=22;j++) {
                    StatusEffect first=Vars.content.getByID(ContentType.status,i);
                    StatusEffect second=Vars.content.getByID(ContentType.status,j);
                    label=type.name+" "+first.name+" then "+second.name;
                    Vars.state.rules.unitHealthMultiplier=i%2==0 ? 1.35f : 0.85f;
                    Vars.state.rules.teams.get(Team.sharded).unitHealthMultiplier=j%2==0 ? 1.25f : 1f;
                    var u=type.create(Team.sharded);
                    u.set(128,128);
                    u.controller(new AIController(){ @Override public void updateUnit(){} });
                    u.add();
                    u.health=type.health-10f;
                    u.shield=switch((i+j)%3) { case 0 -> 0f; case 1 -> 2.75f; default -> 14f; };
                    u.apply(first,32.5f);
                    for (tick=0;tick<45;tick++) {
                        Time.time=++frames;
                        if (tick==5) u.apply(second,33.25f);
                        if (tick==11) u.apply(first,18f);
                        u.update();
                        check(data,"health",u.health);
                        check(data,"shield",u.shield);
                        check(data,"speed",u.speedMultiplier());
                        check(data,"health multiplier",u.healthMultiplier());
                        check(data,"damage",u.damageMultiplier());
                        check(data,"reload",u.reloadMultiplier());
                        check(data,"build",u.buildSpeedMultiplier());
                        check(data,"drag",u.dragMultiplier());
                        check(data,"armor override",u.armorOverride());
                        boolean disarmed=data.readBoolean();
                        if (disarmed!=u.disarmed()) mismatch("disarmed",disarmed,u.disarmed());
                        int bits=0, rustBits=data.readInt();
                        for (int index=0;index<=22;index++) if (u.statusBits().get(index)) bits|=1<<index;
                        if (bits!=rustBits) mismatch("active effects",rustBits,bits);
                        check(data,"duration 1",u.getDuration(first));
                        check(data,"duration 2",u.getDuration(second));
                    }
                    u.remove();
                }
            }
            if (data.read()!=-1 || frames!=130680) throw new AssertionError("invalid status fixture length");
        }
        if (!differences.isEmpty()) throw new AssertionError("differing updates "+differences);
        CheckFloorTurns.run(args[0]);
        CheckDrownTurns.run(args[0]);
        System.out.println("OK status ticks build="+Version.buildString()+" units=6 pairs=484 frames="+frames);
    }
}
