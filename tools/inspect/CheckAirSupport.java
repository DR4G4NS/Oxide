import arc.math.Mathf;
import arc.math.geom.QuadTree;
import arc.math.geom.Rect;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.GameState;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.content.UnitTypes;
import mindustry.world.blocks.campaign.LaunchPad.LaunchPadBuild;
import mindustry.world.blocks.defense.MendProjector.MendBuild;
import mindustry.world.blocks.defense.OverdriveProjector.OverdriveBuild;
import mindustry.world.blocks.defense.ForceProjector.ForceBuild;
import mindustry.world.blocks.defense.ShockwaveTower.ShockwaveTowerBuild;
import mindustry.world.blocks.defense.RegenProjector.RegenProjectorBuild;
import mindustry.world.blocks.defense.turrets.BaseTurret.BaseTurretBuild;
import mindustry.world.blocks.defense.turrets.PointDefenseTurret.PointDefenseBuild;
import mindustry.world.blocks.payloads.BuildPayload;
import mindustry.world.blocks.units.RepairTurret.RepairPointBuild;
import mindustry.world.consumers.ConsumeItems;

/** Exercise the live world effects of buildings in a Disrupt's hold.
 * The target and projectiles stay still while the carrier moves. */
public final class CheckAirSupport {
    static final Map<String,Integer> errors=new TreeMap<>();
    static final Set<String> seen=new HashSet<>();
    static int id,mode,tick,cases,steps;
    static final int[] activity=new int[7];
    static DataInputStream in;
    static void compare(String key,float a,float b){
        if(Math.abs(a-b)<=0.0006f)return;
        errors.merge(key,1,Integer::sum);
        if(seen.add(id+"/"+mode+"/"+key))System.err.println(id+"/"+mode+" t="+tick+" "+key+" Rust="+a+" JAR="+b);
    }
    static void check(String key,float b)throws IOException{compare(key,in.readFloat(),b);}

    static void run()throws Exception{
        id=in.readShort();
        mode=in.readUnsignedByte();
        Vars.state=new GameState();
        Vars.state.rules.unitCap=1000;
        Groups.init();
        Groups.resize(-250,-250,820,820);
        Vars.indexer=new BlockIndexer();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        var cell=Vars.world.tile(19,15);
        cell.setBlock(Vars.content.block(349),Team.sharded,0);
        var duo=cell.build;
        duo.health=10;
        Team.sharded.data().buildingTree=new QuadTree<>(new Rect(0,0,320,320));
        Team.sharded.data().buildingTree.insert(duo);
        var placed=Vars.world.tile(25,12);
        if(mode==3){
            placed.setBlock(Vars.content.block(id),Team.sharded,0);
            placed.build.liquids.set(Vars.content.liquid(8),10);
        }
        var ally=UnitTypes.dagger.create(Team.sharded);
        ally.id=43;
        ally.set(152,104);
        ally.health=1;
        ally.add();
        var foe=UnitTypes.flare.create(Team.crux);
        foe.id=44;
        foe.set(184,96);
        foe.health=10000;
        foe.add();
        var carrier=UnitTypes.disrupt.create(Team.sharded);
        var hold=(Payloadc)carrier;
        Mathf.rand.setSeed(1111);
        var payload=new BuildPayload(Vars.content.block(id),Team.sharded);
        var b=payload.build;
        for(var p:new BuildPayload[]{payload,CheckAirPower.load(410,0,0)}){
            if(!hold.canPickupPayload(p) || !p.build.canPickup())throw new AssertionError("capacity "+id);
            hold.addPayload(p);
        }
        if(id>=245 && id<=248){
            var input=(ConsumeItems)b.block.findConsumer(c -> c instanceof ConsumeItems);
            for(var stack:input.items)b.items.add(stack.item,5);
        }
        if(id==252)b.liquids.set(Vars.content.liquid(9),30);
        if(id==253){
            b.liquids.set(Vars.content.liquid(8),10);
            b.items.add(Vars.content.item(11),2);
        }
        if(id==254)b.liquids.set(Vars.content.liquid(10),15);
        if(id==397)b.liquids.set(Vars.content.liquid(7),50);
        Bullet bullet=null;
        Time.clear();
        Time.time=240;
        Time.setInternalTime(240);
        for(tick=1;tick<=480;tick++){
            Time.update();
            Vars.state.updateId++;
            if(tick==145 || tick==255)Vars.world.tileChanges++;
            carrier.set(in.readFloat(),in.readFloat());
            carrier.vel.setZero();
            boolean pause=tick>=65 && tick<=170;
            b.enabled=mode!=1 || !pause;
            Vars.state.rules.unitPayloadUpdate=mode!=2 || !pause;
            if(b instanceof LaunchPadBuild pad && tick%100==1){
                pad.launchCounter=id==426?1188:1788;
                pad.items.clear();
                pad.items.add(Vars.content.item(0),b.block.itemCapacity);
                if(id==427)b.liquids.set(Vars.content.liquid(2),40);
            }
            duo.update();
            if(tick%60==1){
                if(bullet!=null && bullet.isAdded())bullet.remove();
                bullet=Vars.content.bullet(6).create(null,Team.crux,150,120,0);
                bullet.damage=45;
            }
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            Groups.bullet.updatePhysics();
            carrier.update();
            if(mode==3){
                placed.build.power.status=1;
                placed.build.update();
            }
            compare("efficiency",in.readUnsignedByte(),(int)(255*b.efficiency));
            compare("optional",in.readUnsignedByte(),(int)(255*b.optionalEfficiency));
            check("duo",duo.health);
            check("speed",duo.timeScale());
            check("ally",ally.health);
            check("enemy",foe.health);
            check("vx",foe.vel.x);
            check("vy",foe.vel.y);
            check("bullet",bullet.isAdded()?bullet.damage:-1);
            if(b instanceof MendBuild m){
                check("heat",m.heat);
                check("phase",m.phaseHeat);
                check("charge",m.charge);
            }else if(b instanceof OverdriveBuild o){
                check("heat",o.heat);
                check("phase",o.phaseHeat);
                check("charge",o.charge);
            }else if(b instanceof ForceBuild f){
                check("radius",f.realRadius());
                check("buildup",f.buildup);
            }else if(id==252){
                check("nitrogen",b.liquids.currentAmount());
            }else if(b instanceof RegenProjectorBuild r){
                check("warmup",r.warmup);
                check("optionalClock",r.optionalTimer);
                check("regen",b.liquids.currentAmount());
            }else if(b instanceof ShockwaveTowerBuild q){
                check("heat",q.heat);
                check("cycle",q.reloadCounter);
                check("shock",b.liquids.currentAmount());
            }else if(b instanceof RepairPointBuild p){
                check("repair",p.rotation);
            }else if(b instanceof BaseTurretBuild t){
                check("rotation",t.rotation);
                check("reload",t instanceof PointDefenseBuild q?q.reloadCounter:0);
            }else if(b instanceof LaunchPadBuild p){
                check("counter",p.launchCounter);
                int count=0;
                float x=0,y=0;
                for(var entity:Groups.all)if(entity instanceof LaunchPayload e){
                    x=e.x();
                    y=e.y();
                    count++;
                }
                check("launches",count);
                check("x",x);
                check("y",y);
            }
            boolean[] flags={duo.health>10,duo.timeScale()>1,ally.health>1,foe.health<10000,
                id==359&&!bullet.isAdded(),id==249&&!bullet.isAdded(),b instanceof LaunchPadBuild&&b.items.total()==0};
            for(int i=0;i<flags.length;i++)if(flags[i])activity[i]++;
            steps++;
        }
        if(mode==3)placed.setAir();
        cell.setAir();
        cases++;
    }

    public static void main(String[] args)throws Exception{
        CheckAirPower.init();
        var path=Path.of(args[0],"support-flight.bin");
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            in=stream;
            while(in.available()>0)run();
        }
        if(cases!=46 || steps!=22080 || !Arrays.equals(activity,new int[]{3703,2236,4281,1407,877,1311,2270}) || !errors.isEmpty())
            throw new AssertionError("air support "+errors+" activity="+Arrays.toString(activity));
        System.out.println("OK air support build="+Version.buildString()+" cases="+cases+" steps="+steps+" activity="+Arrays.toString(activity));
    }
}
