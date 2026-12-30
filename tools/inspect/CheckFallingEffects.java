import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.type.StatusEffect;

/** Execute full generated unit turns, checking status duration, vitals and
 * the reliable lifecycle messages through damage and removal. */
final class CheckFallingEffects {
    static final class Lifecycle extends Net {
        int uid, sequence;
        Lifecycle(){super(null);}
        public boolean active(){return true;}
        public boolean server(){return true;}
        public boolean client(){return false;}
        public void send(Object packet,boolean reliable){
            if(packet instanceof UnitDeathCallPacket p){
                if(!reliable||p.uid!=uid)throw new AssertionError("incorrect death");
                sequence=sequence*10+1;
            }else if(packet instanceof UnitDestroyCallPacket p){
                if(!reliable||p.uid!=uid)throw new AssertionError("incorrect destruction");
                sequence=sequence*10+2;
            }
        }
    }

    final Lifecycle net=new Lifecycle();
    final Map<String,Integer> errors=new TreeMap<>();
    String where;
    int cases, flights, deaths, removed, both;
    void check(String field,double rust,double jar){
        if(rust!=jar && errors.merge(field,1,Integer::sum)<=3)
            System.err.println(where+" "+field+" Oxide="+rust+" JAR="+jar);
    }

    void scenario(DataInputStream in,Path dir)throws Exception{
        int kind=in.readShort(),mode=in.readUnsignedByte();
        net.uid=in.readInt();
        var effects=new StatusEffect[in.readUnsignedByte()];
        for(int i=0;i<effects.length;i++)effects[i]=Vars.content.statusEffects().get(in.readShort());
        String label="effects-"+kind+"-"+mode;
        Time.clear();
        Time.time=0;
        Time.delta=1;
        CheckWorldSave.load(dir.resolve(label+".msav"));
        var u=Groups.unit.getByID(net.uid);
        boolean killed=mode==0 || mode==4 || mode==7;
        if(u==null || u.type.id!=kind || (u.health>0)!=(killed||mode>=11))throw new AssertionError(label+" setup");
        if(killed)u.killed();
        var original=Vars.net;
        try{
            Vars.net=net;
            for(int tick=1;tick<=49;tick++){
                where=label+" t="+tick;
                net.sequence=0;
                Time.update();
                Time.time=tick;
                Vars.state.updateId++;
                Vars.state.teams.updateTeamStats();
                if(u.isAdded())u.update();
                check("events",in.readUnsignedByte(),net.sequence);
                if(net.sequence==1||net.sequence==12)deaths++;
                if(net.sequence==2||net.sequence==12)removed++;
                if(net.sequence==12)both++;
                boolean added=in.readBoolean();
                check("present",added?1:0,u.isAdded()?1:0);
                if(u.isAdded())flights++;
                if(!added)continue;
                check("dead",in.readBoolean()?1:0,u.dead?1:0);
                check("health",in.readFloat(),u.health);
                check("shield",in.readFloat(),u.shield);
                check("elevation",in.readFloat(),u.elevation);
                check("x",in.readFloat(),u.x);
                check("y",in.readFloat(),u.y);
                check("vx",in.readFloat(),u.vel.x);
                check("vy",in.readFloat(),u.vel.y);
                check("rotation",in.readFloat(),u.rotation);
                check("speed",in.readFloat(),u.speedMultiplier());
                check("health multiplier",in.readFloat(),u.healthMultiplier());
                check("damage",in.readFloat(),u.damageMultiplier());
                check("reload",in.readFloat(),u.reloadMultiplier());
                check("build",in.readFloat(),u.buildSpeedMultiplier());
                check("drag",in.readFloat(),u.dragMultiplier());
                check("disarmed",in.readBoolean()?1:0,u.disarmed()?1:0);
                for(var effect:effects)check(effect.name,in.readFloat(),u.getDuration(effect));
            }
        }finally{Vars.net=original;}
        if(u.isAdded()!=(mode==10||mode==12))throw new AssertionError(label+" unexpected survival");
        cases++;
    }

    void run(Path dir)throws Exception{
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("effects.bin"))))){
            while(in.available()>0)scenario(in,dir);
        }
        System.out.println("Flight effects cases="+cases+" flights="+flights+
            " deaths="+deaths+" removed="+removed+" same tick="+both);
        if(cases!=78 || flights!=3379 || deaths!=34 || removed!=66 || both!=7 || !errors.isEmpty())throw new AssertionError(errors);
    }

    public static void main(String[] args)throws Exception{
        Path dir=Path.of(args[0]);
        Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods=new mindustry.mod.Mods();
        Vars.collisions=new mindustry.entities.EntityCollisions();
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        new CheckFallingEffects().run(dir);
        new CheckFlightProperties().run(dir);
        CheckCoreEffects.run(dir);
        System.out.println("OK falling effects build="+Version.buildString()+" cases=78");
    }
}
