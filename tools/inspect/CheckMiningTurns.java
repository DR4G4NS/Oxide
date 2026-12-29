import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.entities.units.BuildPlan;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Administration.Config;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;

/** Two remote Alpha units contest core capacity, ore and construction work. */
final class CheckMiningTurns {
    static final Map<String,Integer> mismatches=new TreeMap<>();
    static int trial,tick,receipts;
    static void check(String label,float jar,float rust){
        if(jar!=rust && mismatches.merge(label,1,Integer::sum)<=4)
            System.err.printf("trial=%d tick=%d %s JAR=%s Oxide=%s%n",trial,tick,label,jar,rust);
    }

    static void run(DataInputStream in)throws Exception{
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        var core=CheckBuilderTurns.newWorld();
        Vars.state.set(GameState.State.playing);
        Vars.state.rules.enemyCoreBuildRadius=0;
        Vars.state.rules.coreIncinerates=false;
        int mode=(trial/2)%5;
        int limit=core.storageCapacity=core.block.itemCapacity;
        check("capacity",limit,in.readInt());
        core.items.set(Items.copper,mode==0?limit-1:mode==1?0:50);
        var target=Vars.world.tile(44,104);
        var ore=mode==2?target:Vars.world.tile(43,100);
        ore.setOverlay(Blocks.oreCopper);
        Unit[] units=new Unit[2];
        for(int n=0;n<2;n++){
            int i=trial%2==1?1-n:n;
            var ship=units[i]=UnitTypes.alpha.create(Team.sharded);
            ship.id=i==0?800:100;
            ship.spawnedByCore=true;
            ship.set(320f+16f*i,800f);
            ship.add();
            ship.updateLastPosition();
            CheckPlayerMining.claim(ship,ship.id+1);
            if(mode==0 || i==1 || mode==3){
                ship.mineTile=ore;
                ship.mineTimer=64f;
            }
            if(mode!=0 && i==0)ship.addBuild(new BuildPlan(44,104,0,Blocks.copperWall));
        }
        for(tick=1;tick<=160;tick++){
            Vars.state.rules.editor=trial>=10 && trial<20 && (tick<=32||tick>=80);
            if(trial>=20 && (tick%40==1 || tick%40==16)){
                for(int i=0;i<2;i++){
                    var ship=units[i];
                    float x=(tick%40==1?720f:320f)+i*16f;
                    // Use an exact correction with no dependence on wall-clock jitter.
                    ship.readSyncManual(java.nio.FloatBuffer.wrap(new float[]{ship.rotation,x,ship.y}));
                    ship.updateSpacing(0);
                }
            }
            if(mode==4 && tick==40)core.items.set(Items.copper,limit-1);
            Time.delta=1f;
            Time.update();
            Vars.state.updateId++;
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            if(Vars.state.isEditor()){
                Groups.unit.update(u->u.isPlayer()||u.spawnedByCore);
            }else{
                Groups.unit.update();
                Groups.build.update();
            }
            check("stock",core.items.get(Items.copper),in.readInt());
            for(Unit ship:units){
                check("pose",ship.x,in.readFloat());
                check("ore",ship.mineTile==null?-1:ship.mineTile.pos(),in.readInt());
                check("clock",ship.mineTimer,in.readFloat());
                check("hold",ship.stack.amount,in.readInt());
                if(ship.stack.amount>0)receipts++;
            }
            check("block",target.block().id,in.readInt());
            float fraction=target.build instanceof ConstructBuild build?build.progress:target.block()==Blocks.copperWall?1f:0f;
            check("progress",fraction,in.readFloat());
        }
    }
    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        Vars.netServer=new NetServer();
        Config.strict.set(false);
        try(var in=new DataInputStream(Files.newInputStream(Path.of(args[0],"mining-turns.bin")))){
            for(trial=0;trial<30;trial++)run(in);
            if(in.read()!=-1 || !mismatches.isEmpty())throw new AssertionError("receipts="+receipts+" errors="+mismatches);
        }
        System.out.println("OK player mining turns build="+Version.buildString()+" ticks=4800 receipts="+receipts);
    }
}
