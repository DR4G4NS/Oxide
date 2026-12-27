import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.ctype.ContentType;
import mindustry.type.StatusEffect;

/** Initialized status coefficients in the order used by the server. */
public final class ExportStatusStats {
    public static void main(String[] args) {
        arc.util.Log.logger = (level, text) -> {};
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new GameState();
        Vars.content.init();
        for (var s : Vars.content.<StatusEffect>getBy(ContentType.status)) {
            System.out.println(s.id+"\t"+s.name+"\t"+s.speedMultiplier+"\t"+s.damageMultiplier
                +"\t"+s.reloadMultiplier+"\t"+s.healthMultiplier+"\t"+s.buildSpeedMultiplier
                +"\t"+s.dragMultiplier+"\t"+s.damage+"\t"+s.intervalDamage+"\t"+s.intervalDamageTime
                +"\t"+s.intervalDamagePierce+"\t"+s.permanent+"\t"+s.reactive+"\t"+s.disarm);
        }
    }
}
