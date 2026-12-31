import arc.Core;
import java.io.*;
import java.nio.file.*;
import mindustry.*;
import mindustry.ai.*;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.entities.*;
import mindustry.game.*;
import mindustry.io.JsonIO;

/** Compare a fresh World.loadSector to the network and save readers.
 * The shared catalog comparator checks every layer, anchor and module. */
public final class CheckNumbered {
    static int weather;
    static void check(String pass,CheckCatalog.MapState generated){
        generated.compare(pass);
        var original=generated.rules;
        var current=Vars.state.rules;
        CheckCatalog.rule(pass,"sector",original.sector,current.sector);
        CheckCatalog.rule(pass,"planet",original.planet,current.planet);
        CheckCatalog.rule(pass,"waves",original.waves,current.waves);
        CheckCatalog.rule(pass,"attackMode",original.attackMode,current.attackMode);
        CheckCatalog.rule(pass,"environment",original.env,current.env);
        CheckCatalog.rule(pass,"radius",original.enemyCoreBuildRadius,current.enemyCoreBuildRadius);
        CheckCatalog.rule(pass,"weather",original.weather.size,current.weather.size);
        for(int index=0;index<Math.min(original.weather.size,current.weather.size);index++){
            var a=original.weather.get(index);
            var b=current.weather.get(index);
            CheckCatalog.rule(pass,"event",a.weather,b.weather);
            CheckCatalog.rule(pass,"minDuration",a.minDuration,b.minDuration);
            CheckCatalog.rule(pass,"maxDuration",a.maxDuration,b.maxDuration);
            CheckCatalog.rule(pass,"minFrequency",a.minFrequency,b.minFrequency);
            CheckCatalog.rule(pass,"maxFrequency",a.maxFrequency,b.maxFrequency);
            CheckCatalog.rule(pass,"always",a.always,b.always);
            CheckCatalog.rule(pass,"intensity",a.intensity,b.intensity);
            CheckCatalog.rule(pass,"cooldown",a.cooldown,b.cooldown);
            weather++;
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        var root=Path.of(args[0]);
        Core.files=new arc.mock.MockFiles();
        mindustry.graphics.CacheLayer.init();
        CheckWorldSave.setup(root);
        Core.settings.setJson(JsonIO.json);
        Vars.netClient=new NetClient();
        Vars.mods=new mindustry.mod.Mods();
        Vars.universe=new Universe();
        Vars.bases=new BaseRegistry();
        Vars.bases.load();
        Vars.fogControl=new FogControl();
        Vars.collisions=new EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        Loadouts.load();
        Planets.serpulo.updateBaseCoverage();
        boolean all=System.getenv("OXIDE_EXHAUSTIVE_SECTORS")!=null;
        for(var part:Planets.serpulo.sectors){
            int i=part.id;
            if(part.preset!=null || (!all && i!=12 && i!=32 && i!=68 && i!=93))continue;
            Vars.logic.reset();
            Vars.world.resize(8,8).fill();
            CheckCatalog.name=part.toString();
            Vars.world.loadSector(part);
            // Fresh sectors draw from the simulation stream, independently
            // of the processor seed. Replay from the observed input only.
            try(var input=new DataInputStream(Files.newInputStream(root.resolve(i+".weather")))){
                var random=arc.math.Mathf.rand;
                random.setState(input.readLong(),input.readLong());
                arc.Events.fire(new mindustry.game.EventType.PlayEvent());
                if(random.getState(0)!=input.readLong() || random.getState(1)!=input.readLong() || input.read()!=-1)
                    throw new AssertionError("weather random state for sector "+i);
            }
            var generated=new CheckCatalog.MapState(13);
            // SaveVersion persists SectorInfo separately. On a campaign restore
            // Logic uses it for the clock, so verify the archive itself first.
            var meta=mindustry.io.SaveIO.getMeta(new arc.files.Fi(root.resolve(i+".save").toFile()));
            CheckCatalog.rule("meta","waveSpacing",generated.rules.waveSpacing,meta.rules.waveSpacing);
            CheckCatalog.rule("meta","winWave",generated.rules.winWave,meta.rules.winWave);
            CheckCatalog.rule("meta","waves",generated.rules.waves,meta.rules.waves);
            CheckCatalog.rule("meta","attackMode",generated.rules.attackMode,meta.rules.attackMode);
            part.info.prepare(part);
            part.saveInfo();
            Vars.logic.reset();
            CheckMapEdits.join(root.resolve(i+".net"),1,generated.rules.waveSpacing*2f,0d);
            check("join",generated);
            CheckWorldSave.load(root.resolve(i+".save"));
            check("save",generated);
            CheckCatalog.maps++;
        }
        if(CheckCatalog.maps!=(all?194:4) || CheckCatalog.errors!=0)
            throw new AssertionError("sectors="+CheckCatalog.maps+" diffs="+CheckCatalog.differences);
        System.out.printf("OK numbered build=%s sectors=%d cells=%d structures=%d spawns=%d weather=%d%n",
            Version.buildString(),CheckCatalog.maps,CheckCatalog.cells,CheckCatalog.centers,CheckCatalog.groups,weather);
    }
}
