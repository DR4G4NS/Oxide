import arc.Core;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.*;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.entities.*;
import mindustry.game.*;
import mindustry.gen.Building;
import mindustry.io.*;
import mindustry.maps.SectorDamage;

/** Invoke the pinned build's real Control.playSector transfer callback.
 * Bypass only the graphical load dialog and the save-slot selection. */
public final class CheckRecovery {
    static int plans, sites, links, constructs, configs;

    static String config(Object value) throws IOException {
        var bytes=new ByteArrayOutputStream();
        TypeIO.writeObject(Writes.get(new DataOutputStream(bytes)),value);
        return HexFormat.of().formatHex(bytes.toByteArray());
    }

    static List<String> queue() throws IOException {
        var order=new ArrayList<String>();
        for(var p:Team.sharded.data().plans){
            order.add(p.x+","+p.y+" "+p.block+" "+p.rotation+" "+config(p.config));
        }
        return order;
    }

    static void load(Path root,int layout,String stage) throws IOException {
        CheckWorldSave.load(root.resolve(layout+"-"+stage+".msav"));
        Vars.state.teams.updateTeamStats();
        Vars.state.set(GameState.State.playing);
    }

    static void run(Path root,int i) throws Exception {
        CheckCatalog.name="sector recovery "+i;
        load(root,i,"fresh");
        int spawn=Team.sharded.core().pos();
        load(root,i,"lost");
        if(Team.sharded.core()!=null)throw new AssertionError("core still present");
        for(var b:Team.sharded.data().buildings){
            if(b instanceof mindustry.world.blocks.ConstructBlock.ConstructBuild)constructs++;
        }
        Vars.world.tile(spawn).setBlock(Planets.serpulo.defaultCore,Team.sharded);
        SectorDamage.apply(1f);
        var neutral=Team.derelict.data().buildings.<Building>toArray(Building.class);
        var owned=Team.sharded.data().buildings.<Building>toArray(Building.class);
        var pending=Team.sharded.data().plans.toArray(Teams.BlockPlan.class);
        Vars.logic.reset();
        load(root,i,"fresh");
        var transfer=Arrays.stream(Control.class.getDeclaredMethods())
            .filter(m->m.getName().startsWith("lambda$playSector$"))
            .filter(m->Arrays.equals(m.getParameterTypes(),new Class<?>[]{
                Building[].class,Building[].class,Teams.BlockPlan[].class}))
            .findFirst().orElseThrow();
        transfer.setAccessible(true);
        transfer.invoke(null,neutral,owned,pending);
        var expected=new CheckCatalog.MapState(13);
        var before=queue();
        var settings=new TreeMap<Integer,String>();
        for(var t:Vars.world.tiles){
            if(t.build==null || !t.isCenter() || t.team()!=Team.derelict)continue;
            sites++;
            if(t.build.power!=null)links+=t.build.power.links.size;
            if(t.build.config()!=null)configs++;
            settings.put(t.pos(),config(t.build.config()));
        }
        load(root,i,"result");
        expected.compare("save");
        var after=queue();
        CheckCatalog.rule("save","queue",before.size(),after.size());
        plans+=before.size();
        for(int k=0;k<Math.min(before.size(),after.size());k++)
            CheckCatalog.rule("save","plan",before.get(k),after.get(k));
        for(var entry:settings.entrySet()){
            var actual=Vars.world.build(entry.getKey());
            CheckCatalog.rule("save","config",entry.getValue(),actual==null?null:config(actual.config()));
        }
    }

    public static void main(String[] args) throws Exception {
        Version.init();
        var root=Path.of(args[0]);
        Core.files=new arc.mock.MockFiles();
        mindustry.graphics.CacheLayer.init();
        CheckWorldSave.setup(root);
        Core.settings.setJson(JsonIO.json);
        Vars.netClient=new NetClient();
        Vars.mods=new mindustry.mod.Mods();
        Vars.universe=new Universe();
        Vars.fogControl=new FogControl();
        Vars.collisions=new EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        for(int i=0;i<2;i++)run(root,i);
        System.out.printf("recovery sites=%d plans=%d links=%d constructs=%d configs=%d%n",
            sites,plans,links,constructs,configs);
        if(CheckCatalog.errors!=0 || sites==0 || plans==0 || constructs==0 || links==0 || configs==0)
            throw new AssertionError("differences="+CheckCatalog.differences);
        System.out.printf("OK recovery build=%s maps=2 cells=%d%n",Version.buildString(),CheckCatalog.cells);
    }
}
