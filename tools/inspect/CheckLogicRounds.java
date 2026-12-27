import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;

/** Run complete programs on initialized content. Check each launch result
 * before and after two groups of privileged property assignments. */
public final class CheckLogicRounds {
    static final String[] properties={"health","maxHealth","rotation","x","y","velocityX","velocityY",
        "dead","team","range","shootX","shootY","speed","size","color","bulletLifetime","bulletTime","shield","copper"};
    static int failures,rounds,missiles,sensors;
    static final Set<String> fields=new HashSet<>();

    static void diff(String label,int type,int pass,Object rust,Object actual){
        if(fields.add(type+" "+label) && fields.size()<=30)
            System.err.println("bullet "+type+" owner="+pass+" "+label+" Rust="+rust+" Java="+actual);
        ++failures;
    }
    static void sample(DataInputStream in)throws Exception{
        Time.clear();
        Time.time=240f;
        Time.setInternalTime(240f);
        Groups.isClearing=true;
        Groups.unit.clear();
        Groups.bullet.clear();
        Groups.isClearing=false;
        String code=in.readUTF();
        int pass=in.readUnsignedByte(),kind=in.readShort();
        boolean missile=in.readBoolean();
        var exec=new LExecutor();
        exec.privileged=true;
        exec.team=Team.sharded;
        exec.load(LAssembler.assemble(code,true));
        Entityc owner=null;
        // Keep the test owners outside the target indexes. Suppress secondary
        // effects of killing the owner, tested separately with live health.
        if(pass==1){
            var ship=UnitTypes.dagger.create(Team.crux);
            ship.set(80,80);
            ship.vel.set(1.25f,-0.75f);
            ship.dead=true;
            owner=ship;
        }else if(pass==2){
            var wall=Blocks.copperWall.newBuilding().create(Blocks.copperWall,Team.sharded);
            wall.dead=true;
            owner=wall;
        }
        exec.optionalVar("shooter").setobj(owner);
        Mathf.rand.setSeed(9141L);
        for(int i=0;i<exec.instructions.length;i++)exec.runOnce();
        var result=exec.optionalVar("result");
        if(missile){
            if(!result.isobj || result.obj()!=null || Groups.unit.size()!=1 || !exec.textBuffer.toString().equals("null"))
                diff("missile result",kind,pass,"one missile",result.obj()+" units="+Groups.unit.size());
            else if(Groups.unit.first().type!=Vars.content.bullet(kind).spawnUnit)
                diff("missile type",kind,pass,Vars.content.bullet(kind).spawnUnit,Groups.unit.first().type);
            missiles++;
            return;
        }
        if(!(result.obj() instanceof Bullet b) || b.type.id!=kind || b.owner!=owner || !exec.textBuffer.toString().equals("[object]"))
            diff("result",kind,pass,code.split("\n")[1],result.obj()+" text="+exec.textBuffer);
        for(int phase=0;phase<3;phase++){
            for(int i=0;i<properties.length;i++){
                var value=exec.optionalVar("s"+phase+"_"+i);
                boolean obj=in.readBoolean();
                double number=in.readDouble();
                boolean equal=i==14? Double.doubleToRawLongBits(number)==Double.doubleToRawLongBits(value.num()):
                    Math.abs(number-value.num())<=0.0001;
                if(value.isobj!=obj || (obj?value.obj()!=null:!equal))
                    diff(properties[i]+" phase="+phase,kind,pass,obj?"null":number,value.isobj?value.obj():value.num());
                sensors++;
            }
        }
        rounds++;
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        CheckTerrain.init();
        arc.Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        Vars.state.rules.blockDamageMultiplier=0.625f;
        Vars.state.rules.unitDamageMultiplier=1.25f;
        Groups.resize(-250,-250,756,756);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"logic-rounds.bin"))))){
            for(int i=0;i<648;i++)sample(in);
            if(in.read()!=-1)throw new AssertionError("unexpected trailing round");
        }
        if(failures!=0)throw new AssertionError("differences="+failures+" bullets="+rounds+" missiles="+missiles+" sensors="+sensors);
        System.out.println("OK logic rounds build="+Version.buildString()+" rounds="+rounds+" missiles="+missiles+" sensors="+sensors);
    }
}
