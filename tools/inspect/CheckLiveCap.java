import arc.Core;
import arc.mock.MockApplication;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.entities.EntityCollisions;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.net.*;

/** Unit.add and the posted deletion are separate observable operations.
 * Compare packet order using the slot in the newly created group. */
public final class CheckLiveCap {
    static final ArrayDeque<Runnable> posted=new ArrayDeque<>();
    record Notice(int packet,int id) {}
    static final List<Notice> sent=new ArrayList<>();
    static int scenarios, bodies, rejected, effects, destroyed;
    static String context;

    static void equal(String name,int rust,int jar){
        if(rust!=jar)throw new AssertionError(context+" "+name+" Rust="+rust+" JAR="+jar);
    }

    static void run(DataInputStream in) throws Exception {
        Groups.clear();
        Groups.updatePooling();
        Vars.world.resize(40,40).fill();
        for(int i=0;i<40*40;i++)Vars.world.tiles.setPuddle(i,null);
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.state.set(GameState.State.playing);
        posted.clear();
        sent.clear();
        Time.clear();
        Time.delta=1f;
        int mode=in.readUnsignedByte();
        var team=Team.get(in.readUnsignedByte());
        int path=in.readUnsignedByte();
        var kind=Vars.content.unit(in.readShort());
        context="mode="+mode+" team="+team.id+" path="+path+" kind="+kind;
        var rules=Vars.state.rules;
        rules.unitCapVariable=false;
        rules.waveTeam=Team.crux;
        rules.unitCap=in.readInt();
        rules.pvp=mode==3||mode==4;
        rules.editor=mode==5;
        rules.disableUnitCap=mode==6;
        if(mode==7)rules.bannedUnits.add(kind);
        rules.damageExplosions=false;
        rules.unitCrashDamageMultiplier=0f;
        switch(path){
            case 0 -> {
                var group=new SpawnGroup(kind);
                group.team=team;
                for(int i=0;i<5;i++)Vars.spawner.spawnUnit(group,160,160);
            }
            case 1 -> {
                rules.disableUnitCap=true;
                var parent=Vars.content.unit(57).spawn(team,160,160,113);
                rules.disableUnitCap=mode==6;
                parent.kill();
            }
            case 2 -> {
                // BaseBuilderAI and RtsAI both create the core type and
                // call add directly. No factory admission is involved.
                var unit=kind.create(team);
                unit.set(64,64);
                unit.add();
            }
            default -> throw new AssertionError(context);
        }
        var slots=new ArrayList<Integer>();
        for(var u:Groups.unit.copy()){
            if(u.type!=kind||u.team!=team)throw new AssertionError(context+" "+u);
            slots.add(u.id);
        }
        equal("before",in.readUnsignedByte(),slots.size());
        equal("count",in.readUnsignedByte(),team.data().countType(kind));
        bodies+=slots.size();
        int pending=0;
        while(!posted.isEmpty()){
            if(++pending>128)throw new AssertionError("posted loop");
            posted.remove().run();
        }
        equal("after",in.readUnsignedByte(),Groups.unit.size());
        for(var u:Groups.unit.copy())equal("survivor",in.readUnsignedByte(),slots.indexOf(u.id));
        equal("notifications",in.readUnsignedByte(),sent.size());
        for(var e:sent){
            equal("packet",in.readUnsignedByte(),e.packet());
            equal("slot",in.readUnsignedByte(),e.id()==-1?255:slots.indexOf(e.id()));
        }
        equal("kills",in.readInt(),Vars.state.stats.enemyUnitsDestroyed);
        scenarios++;
    }

    public static void main(String[] args)throws Exception{
        Path dir=Path.of(args[0]);
        Version.init();
        CheckWorldSave.setup(dir);
        Vars.mods=new mindustry.mod.Mods();
        Vars.collisions=new EntityCollisions();
        Core.app=new MockApplication(){
            public void post(Runnable action){posted.add(action);}
        };
        Vars.net=new Net(null){
            public boolean server(){return true;}
            public boolean client(){return false;}
            public boolean active(){return true;}
            public void send(Object o,boolean reliable){
                int id;
                if(o instanceof UnitCapDeathCallPacket p){
                    id=p.unit.id; rejected++;
                }else if(o instanceof UnitDestroyCallPacket p){
                    id=p.uid; destroyed++;
                }else if(o instanceof SpawnEffectCallPacket){
                    id=-1; effects++;
                }else return;
                if(reliable==(id==-1))throw new AssertionError(context+" reliability");
                sent.add(new Notice(Net.getPacketId((Packet)o)&255,id));
            }
        };
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("additions.bin"))))){
            while(in.available()>0)run(in);
        }
        System.out.println("OK live caps build="+Version.buildString()+" cases="+scenarios+" bodies="+bodies+
            " rejected="+rejected+" destroyed="+destroyed+" effects="+effects);
    }
}
