import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.ui.fragments.HudFragment;
import mindustry.world.blocks.ControlBlock;

/** Compare the editor action, the dedicated team setter and the subsequent player sync. */
public final class CheckEditorTeams {
    static int steps, transferred;

    static void run(DataInputStream input) throws Exception {
        Groups.clear();
        Time.clear();
        CheckShipping.init();
        int block = input.readShort();
        int mode = input.readUnsignedByte();
        int id = input.readInt();
        // A coreless arena otherwise kills a newly added Dagger before control.
        Vars.state.rules.unitCap = 30;
        Vars.state.rules.editor = mode == 1;
        var player = Player.create();
        player.id = 1;
        player.name = "pilot";
        player.color.set(arc.graphics.Color.white);
        player.team(Team.sharded);
        var tile = Vars.world.tile(20, 21);
        Unit body;
        if (block < 0) {
            body = Vars.content.unit(block == -2 ? 35 : 0).create(Team.sharded);
            body.spawnedByCore = block == -2;
            body.id = id;
            body.set(tile);
            body.add();
        } else {
            tile.setBlock(Vars.content.block(block), Team.sharded);
            body = ((ControlBlock)tile.build).unit();
        }
        player.unit(body);
        for (int value : new int[]{1, 2, 5, 255, 0, 1}) {
            if (mode == 2) player.team(Team.get(value));
            else HudFragment.setPlayerTeamEditor(player, Team.get(value));
            player.update();
            String context = "mode=" + mode + " block=" + block + " team=" + value;
            if (player.unit() != body || player.dead()) throw new AssertionError("lost possession " + context);
            int team = input.readUnsignedByte();
            int owner = input.readUnsignedByte();
            if (team != player.team().id || owner != body.team.id ||
                (block > 0 && owner != tile.build.team.id)) throw new AssertionError("owner " + context);
            if (block > 0 && owner != 1) transferred++;
            var bytes = new ByteArrayOutputStream();
            player.writeSync(Writes.get(new DataOutputStream(bytes)));
            byte[] rust = input.readNBytes(input.readUnsignedShort());
            byte[] jar = bytes.toByteArray();
            if (!Arrays.equals(rust, jar))
                throw new AssertionError(context + " at byte " + Arrays.mismatch(rust, jar) +
                    " rust=" + Arrays.toString(rust) + " jar=" + Arrays.toString(jar));
            steps++;
        }
    }

    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]);
        CheckRoundState.init(dir);
        Vars.unitPhysics = new mindustry.async.PhysicsProcess();
        try (var in = new DataInputStream(Files.newInputStream(dir.resolve("editor-teams.bin")))) {
            while (in.available() > 0) run(in);
        }
        Vars.net = CheckRoundState.recipient;
        Vars.customMapDirectory = new arc.files.Fi(dir.toFile());
        Vars.maps = new mindustry.maps.Maps();
        Vars.waves = new mindustry.game.Waves();
        Vars.player = Player.create();
        Vars.controlPath = new mindustry.ai.ControlPathfinder();
        Vars.pathfinder = new mindustry.ai.Pathfinder();
        for (int mode : new int[]{1, 2}) {
            CheckWorldSave.load(dir.resolve("editor-" + mode + ".msav"));
            var live = (mindustry.world.blocks.defense.turrets.ItemTurret.ItemTurretBuild)
                Vars.world.tile(20, 21).build;
            if (live.team.id != 255 || live.health != 150f || live.totalAmmo != 14 ||
                live.peekAmmo() != ((mindustry.world.blocks.defense.turrets.ItemTurret)live.block)
                    .ammoTypes.get(mindustry.content.Items.copper))
                throw new AssertionError("transferred turret save " + mode);
        }
        System.out.println("OK editor teams build=" + Version.buildString() + " syncs=" + steps +
            " transferred=" + transferred + " saves=2");
    }
}
