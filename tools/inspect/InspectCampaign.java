import java.util.*;
import mindustry.Vars;
import mindustry.content.TechTree;
import mindustry.game.Objectives.*;

/** Export only content identifiers and balance inputs for the vanilla campaign. */
public final class InspectCampaign {
    static String sectors(){
        var rows = new StringBuilder("# sector\tpreset\tid\tcaptureWave\tattackAfterWaves\taddStartingItems\talwaysUnlocked\trequireUnlock\tlastSector\tallowLoadout\tallowDesigns\tshieldSectors\n");
        for(var preset : Vars.content.sectors()){
            if(preset.sector == null || preset.sector.preset != preset) continue;
            var shields = new java.util.StringJoiner(",");
            for(var neighbor : preset.shieldSectors) shields.add(neighbor.planet.name+"-"+neighbor.id);
            rows.append(preset.planet.name).append('-').append(preset.sector.id)
                .append('\t').append(preset.name).append('\t').append(preset.id)
                .append('\t').append(preset.captureWave).append('\t').append(preset.attackAfterWaves)
                .append('\t').append(preset.addStartingItems).append('\t').append(preset.alwaysUnlocked)
                .append('\t').append(preset.requireUnlock).append('\t').append(preset.isLastSector)
                .append('\t').append(preset.sector.allowLaunchLoadout())
                .append('\t').append(preset.sector.allowLaunchSchematics())
                .append('\t').append(shields.length() == 0 ? "-" : shields.toString()).append('\n');
        }
        return rows.toString();
    }

    static String sunlight(){
        var rows=new StringBuilder("# planet\tenabled\torbitOffset\tradius\torbitSeconds\tdaySeconds\tfrom\tto\tmin\tmax\texcluded\n");
        for(var planet : Vars.content.planets()){
            if(!planet.name.equals("serpulo") && !planet.name.equals("erekir"))continue;
            var excluded=new StringJoiner(",");
            for(var s : planet.sectors){
                if(s.preset!=null && s.preset.noLighting)excluded.add(Integer.toString(s.id));
            }
            if(planet.updateLighting && (planet.tidalLock || planet.parent!=planet.solarSystem)){
                throw new AssertionError("unexpected orbit of "+planet);
            }
            rows.append(planet.name).append('\t').append(planet.updateLighting).append('\t')
                .append(planet.orbitOffset).append('\t').append(planet.orbitRadius).append('\t')
                .append(planet.orbitTime).append('\t').append(planet.rotateTime).append('\t')
                .append(planet.lightSrcFrom).append('\t').append(planet.lightSrcTo).append('\t')
                .append(planet.lightDstFrom).append('\t').append(planet.lightDstTo).append('\t')
                .append(excluded.length()==0?"-":excluded.toString()).append('\n');
        }
        return rows.toString();
    }

    static String grid(){
        var rows = new StringBuilder("# sector\tx\ty\tz\tattackBase\tneighbors\n");
        for(var planet:Vars.content.planets()){
            if(!planet.name.equals("serpulo") && !planet.name.equals("erekir"))continue;
            for(var sector:planet.sectors){
                var nearby=new StringJoiner(",");
                for(var neighbor:sector.near())nearby.add(Integer.toString(neighbor.id));
                var position=sector.tile.v;
                rows.append(planet.name).append('-').append(sector.id)
                    .append('\t').append(position.x).append('\t').append(position.y).append('\t').append(position.z)
                    .append('\t').append(sector.hasEnemyBase())
                    .append('\t').append(nearby).append('\n');
            }
        }
        return rows.toString();
    }

    static String research(){
        var rows = new StringBuilder("# planet\tname\ttype\tid\tparent\tcosts(item=amount)\tobjectives\n");
        for(var node : TechTree.all){
            var root = node.rootNode == null ? node : node.rootNode;
            var costs = new StringJoiner(",");
            for(var req : node.requirements) costs.add(req.item.id+"="+req.amount);
            var goals = new StringJoiner(",");
            for(var goal : node.objectives){
                if(goal instanceof Research r) goals.add("research="+r.content.name);
                else if(goal instanceof Produce p) goals.add("produce="+p.content.name);
                else if(goal instanceof SectorComplete c) goals.add("capture="+c.preset.sector.planet.name+"-"+c.preset.sector.id);
                else if(goal instanceof OnSector o) goals.add("base="+o.preset.sector.planet.name+"-"+o.preset.sector.id);
                else if(goal instanceof OnPlanet o) goals.add("planet="+o.planet.name);
                else throw new AssertionError(goal.getClass());
            }
            var entry = node.content;
            rows.append(root.name).append('\t').append(entry.name).append('\t')
                .append(entry.getContentType().ordinal()).append('\t').append(entry.id).append('\t')
                .append(node.parent == null ? "" : node.parent.content.name).append('\t')
                .append(costs).append('\t').append(goals.length()==0 ? "-" : goals).append('\n');
        }
        return rows.toString();
    }

    public static void main(String[] args) throws Exception {
        arc.Core.files = new arc.mock.MockFiles();
        CheckPathfinder.init(8,8);
        System.out.print(switch(args.length==0 ? "sectors" : args[0]){
            case "sectors" -> sectors();
            case "sunlight" -> sunlight();
            case "grid" -> grid();
            case "research" -> research();
            default -> throw new IllegalArgumentException("unknown campaign table");
        });
    }
}
