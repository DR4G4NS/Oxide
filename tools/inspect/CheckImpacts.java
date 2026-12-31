import arc.math.Mathf;
import arc.math.Rand;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.entities.*;
import mindustry.game.Team;
import mindustry.gen.*;

/** Bullet group updates and collision against stationary initialized units
 * or a real wall. Keep hit order, shielding, impulse and status visible. */
public final class CheckImpacts {
    static int kind,mode,tick,bad,hits,repairs,samples;
    static final Set<String> seen=new HashSet<>();
    static final Map<String,Set<Integer>> failed=new TreeMap<>();
    static DataInputStream in;

    static void mismatch(String field,Object rust,Object actual){
        ++bad;
        failed.computeIfAbsent(field,k->new TreeSet<>()).add(kind);
        if(seen.add(kind+"/"+mode+"/"+field) && seen.size()<180)
            System.err.println("kind="+kind+" mode="+mode+" t="+tick+" "+field+" Rust="+rust+" JAR="+actual);
    }
    static void check(String field,float actual)throws Exception{
        float value=in.readFloat();
        if(!(Math.abs(value-actual)<=0.0006f))mismatch(field,value,actual);
    }

    public static void main(String[] args)throws Exception {
        Version.init();
        CheckTerrain.init();
        var seed=Lightning.class.getDeclaredField("lastSeed");
        seed.setAccessible(true);
        var path=Path.of(args[0],"impact-"+Version.buildString()+".bin");
        var kinds=new TreeSet<Integer>();
        int cases=0;
        try(var stream=new DataInputStream(new BufferedInputStream(Files.newInputStream(path)))){
            in=stream;
            while(in.available()>0){
                kind=in.readShort();
                mode=in.readUnsignedByte();
                float x=in.readFloat(),damage=in.readFloat();
                int id=in.readInt();
                kinds.add(kind);
                ++cases;
                Groups.isClearing=true;
                Groups.unit.clear();
                Groups.bullet.clear();
                Groups.isClearing=false;
                Vars.world.resize(40,40).fill();
                arc.Events.fire(new mindustry.game.EventType.WorldLoadEvent());
                Groups.resize(-48,-48,416,416);
                var tile=Vars.world.tile(15,15);
                float hp=mode==4?80:10000;
                Unit u=null;
                if(mode<3){
                    var type=switch(mode){
                        case 1 -> UnitTypes.flare;
                        case 2 -> UnitTypes.scepter;
                        default -> UnitTypes.dagger;
                    };
                    u=type.create(Team.crux);
                    u.set(120,120);
                    u.id=43;
                    u.add();
                    u.updateLastPosition();
                    u.shield=mode==2?0:9;
                    u.health=hp;
                }else{
                    tile.setBlock(Blocks.copperWall,mode==4?Team.sharded:Team.crux,0);
                    tile.build.health=hp;
                    Vars.indexer.addIndex(tile);
                }
                Vars.state.teams.updateTeamStats();
                Groups.unit.updatePhysics();
                Time.clear();Time.time=240;Time.setInternalTime(240);Time.delta=1;
                seed.setInt(null,0);
                Mathf.rand.setSeed(1111+kind);
                Bullet b=Vars.content.bullet(kind).create(null,Team.sharded,x,120,0,damage,1,1,null);
                b.id=id;
                for(tick=1;tick<=6;tick++){
                    Time.update();
                    Groups.unit.updatePhysics();
                    Groups.bullet.updatePhysics();
                    Groups.bullet.update();
                    Groups.bullet.collide();
                    if(u!=null){
                        check("shield",u.shield);
                        check("vx",u.vel.x);
                        check("vy",u.vel.y);
                        for(int effect=1;effect<=22;effect++)
                            check("status"+effect,u.getDuration(Vars.content.statusEffects().get(effect)));
                    }
                    float life=u!=null ? u.health : tile.build==null ? 0 : tile.build.health;
                    check(u!=null?"unit":"wall",life);
                    if(tick==6){
                        if(life<hp)hits++;
                        if(life>hp)repairs++;
                    }
                    var actual=new ArrayList<Short>();
                    for(var p:Groups.bullet)actual.add(p.type.id);
                    Collections.sort(actual);
                    int count=in.readUnsignedShort();
                    var rust=new ArrayList<Short>();
                    for(int i=0;i<count;i++)rust.add(in.readShort());
                    if(!actual.equals(rust))mismatch("rounds",rust,actual);
                    long word=in.readLong(),expected=new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong();
                    if(word!=expected)mismatch("random",word,expected);
                    ++samples;
                }
                if(tile.build!=null)tile.setAir();
                for(var cell:Vars.world.tiles){
                    if(Fires.get(cell)!=null)Fires.remove(cell);
                    if(Puddles.get(cell)!=null)Puddles.get(cell).remove();
                }
            }
        }
        if(cases!=5*kinds.size() || kinds.size()<110 || bad!=0)
            throw new AssertionError("impacts "+cases+" mismatches="+bad+" "+failed);
        System.out.println("OK impacts build="+Version.buildString()+" kinds="+kinds.size()+" cases="+cases+
            " samples="+samples+" damaged="+hits+" repaired="+repairs);
    }
}
