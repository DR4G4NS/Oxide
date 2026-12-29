import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.ai.types.MissileAI;
import mindustry.core.GameState;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.ControlBlock;

/** Track a real MissileAI through unit pickup, death and turret replacement. */
final class CheckMissileOwner {
    static void run(String path) throws Exception {
        var lock=mindustry.entities.units.AIController.class.getDeclaredField("target");
        lock.setAccessible(true);
        var next=mindustry.entities.EntityGroup.class.getDeclaredField("lastId");
        next.setAccessible(true);
        int errors=0,locks=0,turns=0,ticks=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(path,"missile-owner.bin"))))){
            for(int i=0;i<49;i++){
                int bullet=in.readShort(),id=in.readInt(),mode=in.readUnsignedByte();
                Groups.clear();
                Vars.state=new GameState();
                Vars.state.rules.unitCap=100;
                Vars.indexer=new BlockIndexer();
                var belt=Vars.world.tile(17,16);
                var pad=Vars.world.tile(8,8);
                belt.setBlock(Vars.content.block(257),Team.crux,0);
                Vars.indexer.addIndex(belt);
                boolean tower=mode>=3;
                Unit shooter;
                if(tower){
                    pad.setBlock(Vars.content.block(374),Team.sharded,0);
                    shooter=((ControlBlock)pad.build).unit();
                }else{
                    shooter=Vars.content.unit(45).create(Team.sharded);
                    shooter.set(64,64);
                    shooter.add();
                }
                var oct=Vars.content.unit(24).create(Team.sharded);
                oct.set(64,64);
                oct.add();
                var hold=(Payloadc)oct;
                shooter.aimX=136;
                shooter.aimY=128;
                Time.clear();
                Time.setInternalTime(240);
                Time.time=240;
                Time.delta=1;
                next.setInt(null,id);
                Vars.content.bullet(bullet).create(tower?pad.build:shooter,Team.sharded,128,128,90);
                var m=Groups.unit.getByID(id);
                if(((MissileAI)m.controller()).shooter!=shooter)throw new AssertionError("owner "+bullet);
                m.apply(mindustry.content.StatusEffects.disarmed,51f);
                m.updateLastPosition();
                boolean reported=false;
                for(int tick=1;tick<=18;tick++){
                    if(tick==3){
                        if(mode==1){
                            shooter.dead=true;
                            shooter.remove();
                        }else if(mode==2){
                            if(!hold.canPickup(shooter))throw new AssertionError("invalid pickup");
                            hold.pickup(shooter);
                        }else if(mode==3||mode==4||mode==6){
                            if(mode==6){
                                if(!hold.canPickup(pad.build))throw new AssertionError("cannot pick up Scathe");
                                hold.pickup(pad.build);
                            }
                            if(mode==3)pad.build.dead=true;
                            pad.setAir();
                            pad.setBlock(Vars.content.block(374),Team.sharded,0);
                            var live=((ControlBlock)pad.build).unit();
                            live.aimX=128;
                            live.aimY=240;
                            if(shooter==live)throw new AssertionError("same tower");
                        }
                    }
                    if(tick==14&&(mode==0||mode==2||mode==5||mode==6)){
                        if(mode==6){
                            oct.set(196,68);
                            if(!hold.dropLastPayload())throw new AssertionError("cannot place Scathe");
                            var moved=Vars.world.tile(24,8);
                            if(((ControlBlock)moved.build).unit()!=shooter)throw new AssertionError("changed controller");
                        }
                        if(mode==2){
                            int old=shooter.id;
                            if(!hold.dropLastPayload()||shooter.id==old||!shooter.isAdded())throw new AssertionError("no release");
                        }
                        shooter.aimX=80;
                        shooter.aimY=128;
                    }
                    Time.update();
                    Vars.state.teams.updateTeamStats();
                    Groups.unit.updatePhysics();
                    if(shooter.dead()!=(tick>=3&&(mode==1||mode==3)))throw new AssertionError("case="+mode+" tick="+tick+" dead="+shooter.dead());
                    m.vel.setZero();
                    m.update();
                    Object selected=lock.get(m.controller());
                    if(m.dead||selected!=null&&selected!=belt.build)throw new AssertionError("unexpected contact "+m);
                    boolean rust=in.readBoolean();
                    if(selected!=null)locks++;
                    ticks++;
                    if(m.rotation!=90f)turns++;
                    String error=rust!=(selected!=null)?"selected Rust="+rust+" JAR="+!rust:null;
                    for(float actual:new float[]{m.x,m.y,m.vel.x,m.vel.y,m.rotation}){
                        float f=in.readFloat();
                        if(!(Math.abs(f-actual)<=0.0005f)&&error==null)error="Rust="+f+" JAR="+actual;
                    }
                    if(error!=null){
                        if(!reported)System.err.println("missile="+bullet+" case="+mode+" tick="+tick+" "+error);
                        reported=true;
                        errors++;
                    }
                }
                belt.setAir();
                if(tower)pad.setAir();
                if(mode==6)Vars.world.tile(24,8).setAir();
            }
            if(in.read()!=-1)throw new AssertionError("trailing missile owner records");
        }
        System.out.println("Missile owners ticks="+ticks+" locks="+locks+" turns="+turns);
        if(errors!=0)throw new AssertionError(errors+" divergent owner updates");
    }
}
