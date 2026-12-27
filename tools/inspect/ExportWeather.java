import arc.Core;
import java.util.StringJoiner;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.type.weather.ParticleWeather;
import mindustry.world.meta.Attribute;

/** Initialized environmental and unit effects of all built-in weather types. */
public final class ExportWeather {
    public static void main(String[] args){
        arc.util.Log.logger=(level,text)->{};
        Vars.headless=true;
        Core.settings=new arc.Settings();
        mindustry.graphics.CacheLayer.init();
        Vars.content=new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        System.out.println("# id\tname\tduration\tstatus\tstatus_duration\tair\tground\tforce\theat\tspores\twater\toil\tlight\tsand\tsteam");
        for(var w:Vars.content.weathers()){
            var row=new StringJoiner("\t");
            for(Object field:new Object[]{w.id,w.name,w.duration,w.status.id,w.statusDuration,w.statusAir,w.statusGround,w instanceof ParticleWeather p?p.force:0f}){
                row.add(String.valueOf(field));
            }
            for(var attr:new Attribute[]{Attribute.heat,Attribute.spores,Attribute.water,Attribute.oil,Attribute.light,Attribute.sand,Attribute.steam}){
                row.add(Float.toString(w.attrs.get(attr)));
            }
            System.out.println(row);
        }
    }
}
