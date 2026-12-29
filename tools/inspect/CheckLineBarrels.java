import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Items;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;
import mindustry.world.blocks.payloads.BuildPayload;

/** Tick both holders, their passenger and its projectiles. The first
 * queued salvo is also the handoff point for the two transfer cases. */
final class CheckLineBarrels {
    static final Map<String,Integer> errors=new TreeMap<>();
    static final Set<String> seen=new HashSet<>();
    static int host,id,mode,tick,layouts,shots,delayed,hits,moves;
    static DataInputStream in;

    static void compare(String key,float rust,float jar){
        if(Math.abs(rust-jar)<=.0006f)return;
        errors.merge(key,1,Integer::sum);
        String label=host+"/"+id+"/"+mode+" "+key;
        if(seen.add(label) && seen.size()<=128)
            System.err.println(label+" t="+tick+" Rust="+rust+" JAR="+jar);
    }
    static Building holder(int y){
        var cell=Vars.world.tile(17,y);
        cell.setBlock(Vars.content.block(host),Team.sharded,0);
        return cell.build;
    }

    static void trace()throws Exception{
        host=in.readShort();
        id=in.readShort();
        mode=in.readUnsignedByte();
        CheckFieldTurns.ocean();
        Vars.state.rules.unitPayloadUpdate=false;
        var first=holder(15);
        var last=holder(25);
        var cargo=new BuildPayload(Vars.content.block(id),Team.sharded);
        var gun=(TurretBuild)cargo.build;
        if(id==354)gun.power.status=1;
        first.handlePayload(first,cargo);
        var target=CheckFieldTurns.unit(3100000,id==350?15:0,2,218,154,0);
        target.health=100000;
        target.shield=9;
        Mathf.rand.setSeed(1111);
        boolean moved=false;
        for(tick=1;tick<=248;tick++){
            Time.update();
            Vars.state.updateId++;
            if(id!=354){
                var item=id==350?Items.lead:Items.copper;
                while(gun.acceptItem(gun,item))gun.handleItem(gun,item);
            }
            target.updateLastPosition();
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            if(first.power!=null)first.power.status=last.power.status=1;
            first.update();
            last.update();
            Groups.bullet.updatePhysics();
            Groups.bullet.update();
            Groups.bullet.collide();
            if((moved?last:first).getPayload()!=cargo)throw new AssertionError("lost holder");
            compare("angle",in.readFloat(),gun.rotation);
            compare("reload",in.readFloat(),gun.reloadCounter);
            compare("shots",in.readInt(),gun.totalShots);
            compare("scheduled",in.readInt(),gun.queuedBullets);
            compare("bullets",in.readInt(),Groups.bullet.size());
            compare("hp",in.readFloat(),target.health);
            compare("shield",in.readFloat(),target.shield);
            if(gun.queuedBullets>0){
                delayed++;
                if(!moved && mode>0){
                    last.handlePayload(last,first.takePayload());
                    moved=true;
                    moves++;
                }
            }
        }
        shots+=gun.totalShots;
        if(target.health<100000)hits++;
        layouts++;
    }

    public static void main(String[] args)throws Exception{
        CheckAirPower.init();
        Time.setDeltaProvider(()->1f);
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"line-barrels.bin"))))){
            in=stream;
            while(stream.available()>0)trace();
        }
        System.out.println("OK line barrels build="+Version.buildString()+" layouts="+layouts+" ticks="+(layouts*248)+
            " shots="+shots+" queued="+delayed+" hits="+hits+" moves="+moves);
        if(!errors.isEmpty() || layouts!=54 || shots!=1080 || delayed!=4068 || hits!=54 || moves!=36)
            throw new AssertionError("line turrets "+errors);
    }
}
