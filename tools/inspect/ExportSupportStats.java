import arc.Core;
import mindustry.Vars;
import mindustry.core.ContentLoader;
import mindustry.core.GameState;
import mindustry.world.blocks.defense.turrets.*;

/** Initialized values of support turrets whose targets do not use a firing pattern. */
public final class ExportSupportStats {
    public static void main(String[] args) {
        arc.util.Log.logger = (level, text) -> {};
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.state = new GameState();
        Vars.content.init();
        int id = 0;
        System.out.println("# id block point_defense range turn cone retarget reload damage force scaled_force air ground");
        for (var block : Vars.content.blocks()) {
            if (block instanceof PointDefenseTurret t) {
                if (t.coolant != null) throw new AssertionError("unexpected coolant " + t);
                System.out.println(id+++"\t"+t.id+"\ttrue\t"+t.range+"\t"+t.rotateSpeed+"\t"+t.shootCone+
                    "\t"+t.retargetTime+"\t"+t.reload+"\t"+t.bulletDamage+"\t0.0\t0.0\tfalse\tfalse");
            } else if (block instanceof TractorBeamTurret t) {
                if (t.coolant != null || t.status != mindustry.content.StatusEffects.none)
                    throw new AssertionError("unexpected effect or coolant " + t);
                System.out.println(id+++"\t"+t.id+"\tfalse\t"+t.range+"\t"+t.rotateSpeed+"\t"+t.shootCone+
                    "\t"+t.retargetTime+"\t0.0\t"+t.damage+"\t"+t.force+"\t"+t.scaledForce+
                    "\t"+t.targetAir+"\t"+t.targetGround);
            }
        }
    }
}
