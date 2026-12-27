import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Blocks;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.RadarTarget;
import mindustry.world.blocks.defense.turrets.Turret;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;

/** Exercise all unit classes at both elevation cutoffs. Stock gun searches
 * and projectile eligibility are measured separately during transitions. */
public final class CheckLift {
    static int heights,eligible,checks,transitions,scans;
    static String label;

    static void same(DataInputStream in,String key,boolean actual)throws IOException{
        boolean expected=in.readBoolean();
        if(expected!=actual)throw new AssertionError(label+" "+key+" Oxide="+expected+" stock="+actual);
        checks++;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        var block=(Turret)Blocks.duo;
        var tile=Vars.world.tile(16,16);
        tile.setBlock(block,Team.sharded,0);
        var gun=(TurretBuild)tile.build;
        gun.handleItem(gun,mindustry.content.Items.copper);
        var search=TurretBuild.class.getDeclaredMethod("findEnemy",float.class);
        search.setAccessible(true);
        Groups.resize(-48,-48,352,352);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"elevations.bin"))))){
            for(var type:Vars.content.units()){
                boolean live=in.readBoolean();
                var u=type.create(Team.crux);
                u.set(136,128);
                if(live)u.add();
                for(int i=0;i<10;i++){
                    u.elevation=in.readFloat();
                    label=type.name+" height="+u.elevation;
                    same(in,"grounded",u.isGrounded());
                    same(in,"flying",u.isFlying());
                    heights++;
                    if(!u.isGrounded() && !u.isFlying())transitions++;
                    if(live){
                        Vars.state.teams.updateTeamStats();
                        same(in,"ground radar",RadarTarget.ground.func.get(Team.sharded,u));
                        same(in,"air radar",RadarTarget.flying.func.get(Team.sharded,u));
                    }
                    for(int mask=1;mask<=3;mask++){
                        boolean air=(mask&1)!=0,ground=(mask&2)!=0;
                        boolean hit=u.checkTarget(air,ground);
                        same(in,"checkTarget "+mask,hit);
                        if(hit)eligible++;
                        if(live){
                            for(String check:new String[]{"command","autonomous","homing","bullet","beam","lightning"})
                                same(in,check+" "+mask,hit);
                            block.targetAir=air;
                            block.targetGround=ground;
                            same(in,"gun "+mask,search.invoke(gun,64f)==u);
                            scans++;
                        }
                    }
                }
                if(live)u.remove();
            }
            if(in.read()!=-1)throw new AssertionError("trailing elevation data");
        }
        System.out.printf("OK flight masks build=%s heights=%d transitions=%d eligible=%d scans=%d checks=%d%n",
            Version.buildString(),heights,transitions,eligible,scans,checks);
    }
}
