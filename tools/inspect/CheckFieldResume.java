import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.entities.abilities.ForceFieldAbility;
import mindustry.gen.*;
import mindustry.io.SaveIO;
import mindustry.world.blocks.payloads.UnitPayload;

/** Compare cooldown across a native save and an Oxide checkpoint. */
public final class CheckFieldResume {
    static int readings, passengers, recovered;

    static void run(Path dir, String source, boolean write) throws Exception {
        CheckWorldSave.load(dir.resolve(source));
        if(Groups.unit.size()!=3)throw new AssertionError(source+" population="+Groups.unit.size());
        if(write)SaveIO.write(new arc.files.Fi(dir.resolve("field-official.msav").toFile()));
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("field.bin"))))){
            int[] types={7,24,66};
            for(int t=0;t<=560;t++)for(int type:types){
                int id=in.readInt();
                Unit unit=Groups.unit.getByID(id);
                String key=source+" "+type+"#"+id+" t="+t;
                if(unit==null || unit.type.id!=type)throw new AssertionError(key+" missing");
                var field=(ForceFieldAbility)unit.abilities[type==66?1:0];
                float before=unit.shield;
                if(t>0)field.update(unit);
                if(before<=0 && unit.shield>0)recovered++;
                CheckTerrain.equal(key,in.readFloat(),unit.shield);
                readings++;
                if(type==24){
                    var hold=((Payloadc)unit).payloads();
                    if(hold.size!=1 || !(hold.first() instanceof UnitPayload p) || p.unit.type.id!=7)
                        throw new AssertionError(key+" passenger");
                    CheckTerrain.equal(key+" passenger",in.readFloat(),p.unit.shield);
                    passengers++;
                }
            }
            if(in.read()!=-1)throw new AssertionError("extra samples");
        }
    }

    public static void main(String[] args) throws Exception {
        var dir=Path.of(args[0]);
        Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods=new mindustry.mod.Mods();
        Time.delta=1f;
        run(dir,"field.msav",true);
        run(dir,"field-json.msav",false);
        System.out.println("OK field resume build="+Version.buildString()+
            " ticks=1120 readings="+readings+" passengers="+passengers+" recovered="+recovered);
    }
}
