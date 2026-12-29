import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.defense.turrets.Turret.TurretBuild;
import mindustry.world.blocks.distribution.*;
import mindustry.world.blocks.payloads.*;
import mindustry.core.Version;

/** A held building updates before its holder moves it. Vary the chassis,
 * the unit-only payload rule and the enabled state of the outer building. */
final class CheckLineCargo {
    static final Map<String,Integer> errors=new TreeMap<>();
    static final Set<String> seen=new HashSet<>();
    static int host,id,mode,tick,layouts,active,shots,records,updates;
    static DataInputStream in;

    static void diff(String key,Object rust,Object jar){
        errors.merge(key,1,Integer::sum);
        String label=host+"/"+id+"/"+mode+" "+key;
        if(seen.add(label) && seen.size()<160)
            System.err.println(label+" t="+tick+" Rust="+rust+" JAR="+jar);
    }
    static void check(String name,float actual)throws IOException{
        float expected=in.readFloat();
        if(!(Math.abs(expected-actual)<0.0001f))diff(name,expected,actual);
    }

    static void trace()throws Exception{
        host=in.readShort();
        id=CheckIdleFlight.id=in.readShort();
        mode=in.readUnsignedByte();
        CheckFieldTurns.ocean();
        Vars.state.rules.unitPayloadUpdate=mode==1;
        var cell=Vars.world.tile(17,15);
        cell.setBlock(Vars.content.block(host),Team.sharded,0);
        var outer=cell.build;
        outer.enabled=mode!=2;
        var cargo=new BuildPayload(Vars.content.block(id),Team.sharded);
        var b=cargo.build;
        switch(id){
            case 181,308->b.items.add(Items.coal,6);
            case 183->{b.items.add(Items.sand,9);b.items.add(Items.coal,6);}
            case 193->b.liquids.add(Liquids.slag,10);
            case 257->b.handleStack(Items.copper,2,null);
            case 259->{
                b.handleStack(Items.copper,4,null);
                var belt=(StackConveyor.StackConveyorBuild)b;
                belt.link=(15<<16)|15;
                belt.cooldown=.85f;
            }
            case 274->b.handleItem(b,Items.copper);
            case 349->{
                while(b.acceptItem(b,Items.copper))b.handleItem(b,Items.copper);
                CheckFieldTurns.unit(3100000,0,2,218,154,0);
            }
        }
        if(id==183 || id==193)b.power.status=1;
        boolean station=host==408 || host==409;
        boolean feeding=host==404 || host==405 || host==417;
        var source=outer;
        if(feeding){
            var from=Vars.world.tile(9,15);
            from.setBlock(Blocks.router,Team.sharded,0);
            source=from.build;
        }
        if(station && !outer.acceptPayload(outer,cargo)) throw new AssertionError("denied "+host+"/"+id);
        if(host==408 && mode==1)outer.items.add(id==349?Items.copper:Items.coal,12);
        cargo.set(source.x,outer.y,0);
        outer.handlePayload(source,cargo);
        Time.time=0;
        Time.setInternalTime(0);
        Mathf.rand.setSeed(1111);
        int duration=feeding?8:144;
        for(tick=1;tick<=duration;tick++){
            updates++;
            Time.delta=new float[]{1,.5f,1.5f,.75f,1.25f}[(tick-1)%5];
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            Vars.state.updateId++;
            if(id==349){
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
            }
            if(outer.power!=null)outer.power.status=1f;
            outer.update();
            if(outer.getPayload()!=cargo)throw new AssertionError("lost "+host+"/"+id+" t="+tick);
            if(b.efficiency>0)active++;
            for(float e:new float[]{b.efficiency,b.optionalEfficiency}){
                int expected=in.readUnsignedByte(),actual=(int)(255f*Math.min(e,1));
                if(expected!=actual)diff("efficiency",expected,actual);
            }
            switch(id){
                case 257->check("front",((Conveyor.ConveyorBuild)b).ys[1]);
                case 259->check("cooldown",((StackConveyor.StackConveyorBuild)b).cooldown);
                case 274->check("progress",((DuctRouter.DuctRouterBuild)b).progress);
                case 349->{
                    var gun=(TurretBuild)b;
                    check("angle",gun.rotation);
                    check("reload",gun.reloadCounter);
                    int n=in.readInt();
                    if(n!=gun.totalShots)diff("shots",n,gun.totalShots);
                    if(tick==duration)shots+=gun.totalShots;
                }
                default->{
                    for(int i=0;i<=6;i++){
                        int expected=in.readInt(),actual=b.items==null?0:b.items.get(Vars.content.item(i));
                        if(expected!=actual)diff("stock",expected,actual);
                    }
                    check("slag",b.liquids==null?0:b.liquids.get(Liquids.slag));
                }
            }
            if(station){
                for(int i=0;i<=6;i++){
                    int expected=in.readInt(), actual=outer.items.get(Vars.content.item(i));
                    if(expected!=actual)diff("holder"+i,expected,actual);
                }
                check("tank",outer.liquids.get(Liquids.slag));
            }
            if(tick==1 || tick%48==0 || tick==duration){
                var a=CheckIdleFlight.write(CheckIdleFlight.load(in.readNBytes(in.readInt())));
                var c=CheckIdleFlight.write(CheckIdleFlight.load(CheckIdleFlight.write(cargo)));
                int at=Arrays.mismatch(a,c);
                if(at!=-1)diff("sync",at+" "+HexFormat.of().formatHex(a,at,Math.min(a.length,at+10)),
                    at+" "+HexFormat.of().formatHex(c,at,Math.min(c.length,at+10)));
                records++;
            }
        }
        layouts++;
    }

    public static void main(String[] args)throws Exception{
        CheckAirPower.init();
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"line-cargo.bin"))))){
            in=stream;
            while(stream.available()>0)trace();
        }
        System.out.println("OK line cargo build="+Version.buildString()+" layouts="+layouts+
            " updates="+updates+" active="+active+" shots="+shots+" records="+records);
        if(!errors.isEmpty() || layouts!=306 || updates!=31824 || active!=30904 || shots!=158 || records!=1044)
            throw new AssertionError("line coverage "+errors);
    }
}
