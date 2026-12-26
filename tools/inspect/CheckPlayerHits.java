import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.storage.CoreBlock;

/** Validate shield, hitbox, armor, allegiance and wall contacts on all core ships. */
public final class CheckPlayerHits {
    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        var tile=Vars.world.tile(14,16);
        int failed=0,cases=0,hits=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"bullet-pvp.bin"))))){
            for(;cases<384;cases++){
                var core=(CoreBlock)Vars.content.block(in.readShort());
                var type=Vars.content.bullet(in.readShort());
                float offset=in.readFloat();
                var team=Team.get(in.readUnsignedByte());
                boolean wall=in.readBoolean();
                Vars.state.rules.unitHealthMultiplier=in.readFloat();
                Time.clear();
                Groups.isClearing=true;
                Groups.unit.clear();
                Groups.bullet.clear();
                Groups.isClearing=false;
                tile.setAir();
                if(wall)tile.setBlock(Vars.content.block(216),Team.sharded,0);
                var u=core.unitType.create(Team.sharded);
                u.spawnedByCore=true;
                u.set(152,128+offset);
                u.shield=4;
                u.add();
                u.updateLastPosition();
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                type.create(null,team,70,128,0);
                boolean first=true;
                for(int tick=0;tick<=40;tick++){
                    if(tick>0){
                        Groups.bullet.updatePhysics();
                        Groups.bullet.update();
                        Groups.bullet.collide();
                        Time.update();
                    }
                    float hp=in.readFloat(),shield=in.readFloat(),block=in.readFloat();
                    int count=in.readUnsignedByte();
                    float actualWall=wall ? tile.build.health:0;
                    if(Math.abs(hp-u.health)>0.0005f || Math.abs(shield-u.shield)>0.0005f ||
                            Math.abs(block-actualWall)>0.0005f || count!=Groups.bullet.size()){
                        if(first && ++failed<18)System.err.println(u.type+" bullet="+type.id+" team="+team.id+" offset="+offset+" tick="+tick+
                            " HP="+hp+"/"+u.health+" shield="+shield+"/"+u.shield+" wall="+block+"/"+actualWall+" count="+count+"/"+Groups.bullet.size());
                        first=false;
                    }
                }
                if(u.health<core.unitType.health)++hits;
            }
            if(in.read()!=-1)throw new AssertionError("Trailing player data");
        }
        System.out.println("PvP cases="+cases+" ticks="+(cases*40)+" core ship hits="+hits);
        if(failed!=0)throw new AssertionError("Player hit differences="+failed);
        System.out.println("OK PvP trajectories build="+Version.buildString());
    }
}
