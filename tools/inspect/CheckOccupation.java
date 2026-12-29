import arc.math.Mathf;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.core.GameState;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.Tile;

/** Observe the group after sector capture. The wave team's delayed
 * cleanup is separate from the per-unit check for teams without players. */
final class CheckOccupation {
    static int deaths,uid,sequence;

    static void run(Path dir)throws Exception{
        var link=Vars.net;
        Vars.net=new Net(null){
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public void send(Object message, boolean reliable){
                if(message instanceof UnitDeathCallPacket p){
                    if(!reliable || p.uid!=uid)throw new AssertionError("unexpected campaign death "+p.uid);
                    deaths++;
                    sequence=sequence*10+1;
                }else if(message instanceof UnitDestroyCallPacket p){
                    if(!reliable || p.uid!=uid)throw new AssertionError("unexpected campaign destruction "+p.uid);
                    sequence=sequence*10+2;
                }
            }
        };
        Vars.unitPhysics=new mindustry.async.PhysicsProcess();
        int errors=0,live=0,falling=0,removed=0,kills=0;
        int[] modes=new int[12];
        Vars.world.setGenerating(true);
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("occupation.bin"))))){
            for(int n=0;n<192;n++){
                Groups.clear();
                Time.clear();
                Time.setInternalTime(100);
                Time.time=100f;
                Mathf.rand.setSeed(177);
                int mode=in.readUnsignedByte();
                var team=Team.get(in.readUnsignedByte());
                int kind=in.readShort();
                uid=in.readInt();
                float elevation=in.readFloat();
                Vars.state=new GameState();
                Vars.state.set(GameState.State.playing);
                Vars.state.gameOver=mode==6;
                var r=Vars.state.rules;
                r.defaultTeam=Team.get(mode==7?3:1);
                r.waveTeam=Team.crux;
                r.waves=mode==3;
                r.attackMode=mode==4 || mode==11;
                r.pvp=mode==5;
                r.damageExplosions=false;
                r.unitCap=100;
                if(mode!=0){
                    boolean erekir=mode==2 || mode==7 || mode==9;
                    r.sector=(erekir?Planets.erekir:Planets.serpulo).sectors.get(erekir?36:170);
                    r.sector.info=new mindustry.game.SectorInfo();
                }
                Player visitor=null;
                if(mode>=8 && mode<=10){
                    visitor=Player.create();
                    visitor.id=88;
                    visitor.team(mode==10?Team.crux:team);
                    visitor.add();
                }
                var unit=Vars.content.unit(kind).create(team);
                unit.id=uid;
                unit.set(168,176);
                unit.elevation=elevation;
                unit.controller(new AIController(){@Override public void updateUnit(){}});
                unit.add();
                deaths=sequence=0;
                Vars.indexer=new mindustry.ai.BlockIndexer();
                for(int tick=1;tick<=12;tick++){
                    if(tick==4 && mode==9)visitor.remove();
                    if(tick==4 && mode==11)Call.sectorCapture();
                    Time.delta=1;
                    Time.update();
                    Vars.state.teams.updateTeamStats();
                    Groups.unit.updatePhysics();
                    Groups.unit.update();
                    int stage=unit.isAdded()?(unit.dead?1:0):2;
                    if(stage==0)live++;
                    if(stage==1)falling++;
                    if(stage==2)removed++;
                    int rust=in.readUnsignedByte(),reported=in.readUnsignedByte();
                    float height=in.readFloat(),actual=stage==1?unit.elevation:0;
                    if(rust!=stage || reported!=sequence || height!=actual){
                        errors++;
                        if(++modes[mode]<=3)System.err.println("mode="+mode+" team="+team+" kind="+kind+
                            " tick="+tick+" state="+rust+"/"+stage+" sequence="+reported+"/"+sequence+
                            " descent="+height+"/"+actual);
                    }
                }
                kills+=deaths;
            }
            if(in.read()!=-1)throw new AssertionError("trailing occupation data");
        }
        Vars.net=link;
        System.out.println("OK sector garrisons cases=192 ticks=2304 live="+live+
            " falling="+falling+" removed="+removed+" deaths="+kills);
        if(errors!=0)throw new AssertionError(errors+" mismatches "+java.util.Arrays.toString(modes));
    }
}
