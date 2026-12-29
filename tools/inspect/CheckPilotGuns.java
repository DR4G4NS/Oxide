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

/** Player creation order, held Duo ammunition and projectile order in both entity loops. */
final class CheckPilotGuns {
    static final Map<String,Integer> errors=new TreeMap<>();
    static int layout,tick,shots,samples;

    static void check(String name,float rust,float actual){
        if(Math.abs(rust-actual)<0.001f)return;
        if(errors.merge(name,1,Integer::sum)<=3)
            System.err.println("layout="+layout+" t="+tick+" "+name+" Rust="+rust+" JAR="+actual);
    }

    static Unit add(int slot,int id){
        var team=slot==3?Team.crux:Team.sharded;
        var p=Player.create();
        p.id=70+slot;
        p.name="gun"+slot;
        p.team(team);
        p.con=new CheckPlayerMotion.Local();
        p.con.player=p;
        p.add();
        var ship=Vars.content.unit(slot==3?35:58+slot).create(team);
        ship.id=id;
        ship.set(slot==3?200:96,slot==3?120:88+slot*32);
        ship.spawnedByCore=true;
        ship.health=10000;
        ship.add();
        ship.updateLastPosition();
        p.unit(ship);
        ship.snapSync();
        if(!ship.isRemote())throw new AssertionError("missing player");
        return ship;
    }

    static void run(String dir)throws Exception{
        Vars.emptyTile=new mindustry.world.Tile(32747,32747);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(dir,"avatar-guns.bin"))))){
            for(layout=0;layout<12;layout++){
                CheckFieldTurns.ocean();
                Vars.state.rules.unitPayloadUpdate=true;
                Vars.state.rules.editor=in.readBoolean();
                var guns=new TurretBuild[3];
                for(int i=0;i<3;i++){
                    int slot=in.readInt();
                    var hold=(Payloadc)add(slot,in.readInt());
                    var gun=new BuildPayload(Vars.content.block(349),Team.sharded);
                    if(!hold.canPickupPayload(gun))throw new AssertionError("gun capacity");
                    hold.addPayload(gun);
                    var t=guns[slot]=(TurretBuild)gun.build;
                    while(t.acceptItem(t,Items.copper))t.handleItem(t,Items.copper);
                }
                var target=add(3,in.readInt());
                arc.math.Mathf.rand.setSeed(1111);
                for(tick=1;tick<=128;tick++){
                    CheckFieldTurns.step();
                    if(!Vars.state.rules.editor){
                        Groups.bullet.update();
                        Groups.bullet.collide();
                    }
                    for(var t:guns){
                        check("shots",in.readInt(),t.totalShots);
                        check("angle",in.readFloat(),t.rotation);
                    }
                    check("health",in.readFloat(),target.health);
                    int count=in.readInt();
                    check("count",count,Groups.bullet.size());
                    for(int i=0;i<count;i++){
                        if(i>=Groups.bullet.size()){in.skipNBytes(20);continue;}
                        var b=Groups.bullet.index(i);
                        check("x",in.readFloat(),b.x);
                        check("y",in.readFloat(),b.y);
                        check("vx",in.readFloat(),b.vel.x);
                        check("vy",in.readFloat(),b.vel.y);
                        check("age",in.readFloat(),b.time);
                        samples++;
                    }
                }
                for(var t:guns)shots+=t.totalShots;
            }
            if(in.read()!=-1)throw new AssertionError("trailing pilot guns");
        }
        System.out.println("Pilot guns layouts="+layout+" ticks=1536 shots="+shots+" samples="+samples);
        if(shots!=216 || samples!=9928 || !errors.isEmpty())throw new AssertionError("pilot guns "+errors);
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        run(args[0]);
    }
}
