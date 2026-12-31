import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.logic.LAccess;
import mindustry.ai.BlockIndexer;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.entities.units.BuildPlan;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.*;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Drive BuilderComp with a player queue without autonomous target selection. */
public final class CheckPlayerSites {
    static int cases,ticks,started,finished,snapshots,repriced;
    static String first;
    static Map<String,Integer> failures=new LinkedHashMap<>();
    static void compare(String field,float rust,float java){
        if(rust!=java&&first==null)first=field+" Oxide="+rust+" expected="+java;
    }
    static void snapshot(DataInputStream in,Tile tile,ConstructBuild b)throws Exception{
        int length=in.readUnsignedShort();
        if(length==0){
            if(b!=null)throw new AssertionError("missing snapshot");
            return;
        }
        var body=new DataInputStream(new ByteArrayInputStream(in.readNBytes(length)));
        if(b==null||body.readUnsignedShort()!=1||body.readUnsignedShort()!=body.available()
            ||body.readInt()!=tile.pos()||body.readShort()!=tile.block().id)throw new AssertionError("site snapshot header");
        // Read the network update into a client building. Decoding it
        // into the server's own building would change its cached work time.
        var copy=(ConstructBuild)tile.block().newBuilding().create(tile.block(),b.team);
        copy.readSync(arc.util.io.Reads.get(body),copy.version());
        if(body.available()!=0||copy.current!=b.current||copy.previous!=b.previous||
            copy.progress!=b.progress||copy.health!=b.health||copy.team!=b.team||
            !Arrays.equals((float[])CheckBuilderOrders.fraction.get(b),(float[])CheckBuilderOrders.fraction.get(copy))||
            !Arrays.equals((float[])CheckBuilderOrders.total.get(b),(float[])CheckBuilderOrders.total.get(copy))||
            !Arrays.equals((int[])CheckBuilderOrders.left.get(b),(int[])CheckBuilderOrders.left.get(copy))){
            throw new AssertionError("site snapshot differs "+b+" progress="+copy.progress+"/"+b.progress+
                " health="+copy.health+"/"+b.health+" cost="+copy.buildCost+"/"+b.buildCost+" first="+first);
        }
        if(copy.buildCost!=b.buildCost)repriced++;
        snapshots++;
    }
    static void check(DataInputStream in)throws Exception{
        int kind=in.readShort(),mode=in.readUnsignedByte();
        boolean breaking=(mode&128)!=0;
        mode&=127;
        boolean erekir=kind>=58&&kind<=60;
        int coreId=erekir?kind-58+342:kind>=35&&kind<=37?kind-35+339:339;
        boolean mixed=mode==1||mode==2||mode==11||mode==12||mode==15||mode==16;
        var target=Vars.content.block(erekir?(mixed?239:236):(mixed?221:217));
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.state.set(GameState.State.playing);
        var r=Vars.state.rules;
        r.waves=false;
        r.enemyCoreBuildRadius=0;
        r.planet=erekir?Planets.erekir:Planets.serpulo;
        r.env=r.planet.defaultEnv;
        r.infiniteResources=mode==4;
        r.instantBuild=mode==7;
        var team=Team.sharded;
        team.rules().infiniteResources=mode==3;
        if(mode==2){
            r.buildCostMultiplier=1.25f;
            r.buildSpeedMultiplier=1.25f;
            team.rules().buildSpeedMultiplier=0.75f;
        }
        if(mode==14||mode==16)r.buildCostMultiplier=1.5f;
        if(mode==16)r.buildSpeedMultiplier=0.25f;
        if(mode==10)r.buildSpeedMultiplier=1.75f;
        if(mode==12)r.buildSpeedMultiplier=30f;
        Vars.indexer=new BlockIndexer();
        for(int j=0;j<144;j++)for(int i=0;i<144;i++)Vars.world.tiles.set(i,j,new Tile(i,j,33,0,0));
        var tile=Vars.world.tile(72,59);
        var origin=Vars.world.tile(20,20);
        origin.setBlock(Vars.content.block(coreId),team,0);
        var core=(CoreBuild)origin.build;
        Vars.state.teams.registerCore(core);
        Vars.indexer.addIndex(origin);
        core.storageCapacity=core.block.itemCapacity;
        for(var item:Vars.content.items())core.items.set(item,switch(mode){case 3,4,5->0;case 6->5;case 12->2;default->500;});
        if(breaking){
            tile.setBlock(target,team,0);
            tile.build.health*=0.375f;
            if(mode==2)r.deconstructRefundMultiplier=0.75f;
            if(mode==6)for(var item:Vars.content.items())core.items.set(item,core.storageCapacity-2);
        }
        Unit body=Vars.content.unit(kind).create(team);
        body.set(mode==8?320f:480f,445f);
        body.add();
        body.updateBuilding=mode!=9;
        body.addBuild(breaking?new BuildPlan(72,59):new BuildPlan(72,59,0,target));
        Groups.unit.updatePhysics();
        Vars.state.teams.updateTeamStats();
        first=null;
        int failure=0;
        for(int t=1;t<=480;t++){
            Time.delta=1f;Time.update();Time.time=t;
            if(t==61&&mode==8){body.x=480f;Groups.unit.updatePhysics();}
            if(t==61&&mode==9)body.updateBuilding=true;
            if(!breaking&&t==11&&mode==11)core.items.set(Vars.content.item(erekir?17:10),0);
            if(!breaking&&t==193&&(mode==5||mode==6||mode==11||mode==12))for(var item:Vars.content.items())core.items.set(item,500);
            switch(mode){
                case 13 -> { if(t==11)r.buildCostMultiplier=1.5f; }
                case 14 -> {
                    if(t==11)r.buildCostMultiplier=0.75f;
                    if(t==63)r.buildCostMultiplier=1.25f;
                    if(t==121)r.buildSpeedMultiplier=0.75f;
                }
                case 15 -> {
                    if(t==13)r.buildCostMultiplier=2f;
                    if(t==63)r.buildSpeedMultiplier=0f;
                    if(t==65)r.buildCostMultiplier=1f;
                    if(t==96)r.buildSpeedMultiplier=1.75f;
                }
                case 16 -> {
                    if(t==181)r.buildCostMultiplier=0.5f;
                    if(t==367)r.buildSpeedMultiplier=2f;
                }
                case 17 -> {
                    if(t==9)r.buildCostMultiplier=0f;
                    if(t==13)r.deconstructRefundMultiplier=0.75f;
                    if(t==43)r.buildCostMultiplier=1f;
                }
            }
            body.updateBuildLogic();
            compare("buildX",in.readInt(),(float)body.sense(LAccess.buildX));
            compare("buildY",in.readInt(),(float)body.sense(LAccess.buildY));
            for(var key:new LAccess[]{LAccess.building,LAccess.breaking}){
                var obj=body.senseObject(key);
                compare(key.name(),in.readInt(),obj instanceof mindustry.gen.Building b?b.pos():-1);
            }
            if(t==1&&tile.block()!=(breaking?target:Blocks.air))started++;
            var b=tile.build instanceof ConstructBuild cb?cb:null;
            compare("block",in.readShort(),tile.block().id);
            compare("site health",in.readFloat(),b==null?0:b.health);
            compare("progress",in.readFloat(),b==null?0:b.progress);
            for(int id:new int[]{0,2,10,16,9,17})compare("item"+id,in.readInt(),core.items.get(Vars.content.item(id)));
            var fraction=b==null?null:(float[])CheckBuilderOrders.fraction.get(b);
            var sum=b==null?null:(float[])CheckBuilderOrders.total.get(b);
            var left=b==null?null:(int[])CheckBuilderOrders.left.get(b);
            for(int i=0;i<2;i++){
                boolean present=fraction!=null&&i<fraction.length;
                compare("fraction"+i,in.readFloat(),present?fraction[i]:0);
                compare("paid"+i,in.readFloat(),present?sum[i]:0);
                compare("left"+i,in.readFloat(),present?left[i]:0);
            }
            if(t==60||t==360)snapshot(in,tile,b);
            if(first!=null&&failure==0)failure=t;
            ticks++;
        }
        if(tile.block()==(breaking?Blocks.air:target))finished++;
        if(first!=null){
            String key=(breaking?"break ":"build ")+mode+" "+first.split(" ")[0];
            if(!failures.containsKey(key))System.err.println("mode="+key+" "+body.type.name+" t="+failure+" "+first);
            failures.merge(key,1,Integer::sum);
        }
        cases++;
    }
    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"player-sites.bin"))))){
            while(in.available()>0)check(in);
        }
        String summary="player sites build="+Version.buildString()+" cases="+cases+" ticks="+ticks+" started="+started+" finished="+finished+" snapshots="+snapshots+" repriced="+repriced;
        if(!failures.isEmpty())throw new AssertionError(summary+" "+failures);
        System.out.println("OK "+summary);
    }
}
