import java.nio.file.Path;
import mindustry.Vars;
import mindustry.content.UnitTypes;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Groups;

/** Read the MSAV written after Oxide reopened a large ordered JSON roster. */
final class CheckArmySave {
    public static void main(String[] args) throws Exception {
        Version.init();
        var root = Path.of(args[0]);
        CheckWorldSave.setup(root);
        CheckWorldSave.load(root.resolve("fog-army.msav"));
        int count = 0;
        for (var unit : Groups.unit) {
            if (unit.id != 200000 - 7 * count || unit.type != UnitTypes.dagger
                || unit.team != Team.crux || unit.x != 128f || unit.y != 128f
                || !unit.isAdded() || unit.dead() || Groups.unit.getByID(unit.id) != unit)
                throw new AssertionError("roster index " + count + " unit " + unit.id);
            count++;
        }
        if (count != 6220) throw new AssertionError("restored " + count);
        System.out.println("OK saved army build=" + Version.buildString() + " units=" + count);
    }
}
