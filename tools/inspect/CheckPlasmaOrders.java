import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.UnitTypes;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.Tile;

/** Observe the real move controller. A damaged friendly wall may intercept a
 * plasma round, but the decision to shoot comes from the enemy search. */
final class CheckPlasmaOrders {
    static int checks, differences, launches, triggers;
    static String label;
    static void expect(String name, float rust, float official) {
        checks++;
        if (rust != official && ++differences <= 8)
            System.err.println(label+" "+name+" Oxide="+rust+" JAR="+official);
    }
    static void flag(DataInputStream in, String field, boolean value) throws IOException {
        expect(field, in.readBoolean()?1:0, value?1:0);
    }
    static void scenario(DataInputStream in, Team team, int mode) throws Exception {
        Vars.state = new GameState();
        Vars.state.rules.defaultTeam = team;
        Vars.state.rules.waves = true;
        Vars.state.rules.unitCap = 1000;
        Vars.indexer = new BlockIndexer();
        for (int y=0;y<112;y++) for (int x=0;x<112;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,22,0,0));

        var wall = Vars.world.tile(14,10);
        wall.setBlock(Vars.content.block(216),team,0);
        Vars.indexer.addIndex(wall);
        CheckRepairOrders.set(wall.build,true);
        var u = UnitTypes.oxynoe.create(team);
        u.id=in.readInt();
        u.set(80f,80f);
        u.rotation=0f;
        u.add();
        u.updateLastPosition();
        u.command().command(UnitCommand.moveCommand);
        if(mode==4)u.command().setStance(UnitStance.holdFire);
        if(mode==5)u.apply(mindustry.content.StatusEffects.disarmed,500f);
        Unit foe = null;
        if(mode!=0){
            foe=Vars.content.unit(mode==3?15:0).create(Team.crux);
            foe.set(mode==2?80f:128f,mode==2?128f:80f);
            foe.add();
            foe.updateLastPosition();
        }
        for(int t=1;t<=120;t++){
            label="team="+team.id+" mode="+mode+" t="+t;
            Time.delta=1f;
            Time.update();
            Time.time=1000f+t;
            if(mode==6 && t==61)foe.remove();
            if(t==76)CheckRepairOrders.set(wall.build,false);
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            if(t==1)arc.math.Mathf.rand.setSeed(1111);
            u.update();
            flag(in,"shooting",u.isShooting);
            if(u.isShooting)triggers++;
            expect("aim X",in.readFloat(),u.aimX);
            expect("aim Y",in.readFloat(),u.aimY);
            expect("rotation",in.readFloat(),u.rotation);
            for(int i=0;i<2;i++){
                var m=u.mounts[i];
                flag(in,"shoot",m.shoot);
                flag(in,"rotate",m.rotate);
                expect("mount X",in.readFloat(),m.aimX);
                expect("mount Y",in.readFloat(),m.aimY);
                expect("reload",in.readFloat(),m.reload);
                expect("mount rotation",in.readFloat(),m.rotation);
            }
            expect("launches",in.readInt(),Groups.bullet.size());
            launches+=Groups.bullet.size();
            for(var b:Groups.bullet){
                if(b.owner!=u || b.team!=team || b.type!=u.mounts[0].weapon.bullet)
                    throw new AssertionError(label+" unexpected source");
                b.hit=true;
            }
            Groups.bullet.clear();
        }
        if(foe!=null && foe.isAdded())foe.remove();
        u.remove();
        wall.build.remove();
    }
    static void run(String dir) throws Exception {
        if(UnitTypes.oxynoe.commands.contains(UnitCommand.repairCommand))
            throw new AssertionError("unexpected native repair command");
        var path=Path.of(dir,"plasma-"+Version.buildString()+".bin");
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            for(int team:new int[]{1,5})for(int mode=0;mode<7;mode++)scenario(in,Team.get(team),mode);
            if(in.read()!=-1)throw new AssertionError("extra Oxynoe samples");
        }
        if(differences!=0)throw new AssertionError("Oxynoe "+differences+" differences in "+checks+" values");
        System.out.println("OK plasma orders checks="+checks+" launches="+launches+" triggers="+triggers);
    }
}
