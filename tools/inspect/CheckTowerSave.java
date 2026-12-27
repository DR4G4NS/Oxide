import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;
import mindustry.world.blocks.defense.BuildTurret.BuildTurretBuild;

/** Load a paused construction and a separate queue of place and break plans. */
public final class CheckTowerSave {
    public static void main(String[] args) throws Exception {
        var dir = Path.of(args[0]);
        Version.init();
        CheckWorldSave.setup(dir);
        CheckWorldSave.load(dir.resolve("build-towers.msav"));
        var active = (BuildTurretBuild) Vars.world.tile(64, 64).build;
        var waiting = (BuildTurretBuild) Vars.world.tile(64, 96).build;
        var working = active.unit().plans();
        var queue = waiting.unit().plans();
        if (working.size != 1 || working.first().block != Blocks.copperWallLarge || working.first().x != 44
            || working.first().y != 56 || active.liquids.get(Liquids.nitrogen) <= 0f
            || !(Vars.world.tile(44, 56).build instanceof ConstructBuild site)
            || site.current != Blocks.copperWallLarge || site.progress <= 0f || site.progress >= 1f)
            throw new AssertionError("lost active construction");
        if (waiting.rotation != 118.25f || queue.size != 2 || queue.first().block != Blocks.message
            || queue.first().x != 64 || queue.first().y != 102 || queue.first().rotation != 0
            || !"obra".equals(queue.first().config) || !queue.last().breaking || queue.last().x != 64
            || queue.last().y != 110)
            throw new AssertionError("lost queued configuration rotation=" + waiting.rotation
                + " plans=" + queue + " first="
                + (queue.size > 0
                        ? queue.first().block + "/" + queue.first().config + "/" + queue.first().rotation
                        : "none"));
        System.out.println("OK tower save build=" + Version.buildString() + " towers=2 plans=3 active=1");
    }
}
