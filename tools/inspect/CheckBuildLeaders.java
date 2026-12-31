import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.ai.UnitCommand;
import mindustry.ai.types.*;
import mindustry.content.*;
import mindustry.core.GameState;
import mindustry.entities.units.BuildPlan;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.world.*;
import mindustry.world.blocks.defense.BuildTurret.BuildTurretBuild;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;

/** Player queues viewed by builders after the pilot's turn. Inspect the
 * delegate's two leader references as well as movement and site accounting. */
final class CheckBuildLeaders {
    static int samples, locked, breaking, goals, conflicts, packets, credited;
    static java.lang.reflect.Field delegate;

    static CoreBuild arena(Team team){
        Groups.clear();
        Vars.state=new GameState();
        var rules=Vars.state.rules;
        rules.unitCap=1000;
        rules.waves=false;
        rules.attackMode=team==Team.crux;
        rules.enemyCoreBuildRadius=0;
        team.rules().buildAi=false;
        Vars.indexer=new BlockIndexer();
        for(int y=0;y<144;y++)for(int x=0;x<144;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var base=Vars.world.tile(20,20);
        base.setBlock(Blocks.coreShard,team,0);
        var core=(CoreBuild)base.build;
        Vars.indexer.addIndex(base);
        Vars.state.teams.registerCore(core);
        core.storageCapacity=core.block.itemCapacity;
        core.items.set(Items.copper,500);
        return core;
    }

    static void compare(DataInputStream in, String key, boolean expected)throws IOException{
        if(in.readBoolean()!=expected&&CheckAssistOrders.mismatch==null)
            CheckAssistOrders.mismatch=CheckAssistOrders.label+" t="+CheckAssistOrders.tick+
                " "+key+" JAR="+expected;
    }

    static byte[] finish(ConstructBuild previous,Tile tile)throws IOException{
        if(previous==null||tile.build==previous)return new byte[0];
        if(previous.lastBuilder==null)throw new AssertionError("no finisher");
        packets++;
        if(previous.lastBuilder.isPlayer())credited++;
        var bytes=new ByteArrayOutputStream();
        var out=Writes.get(new DataOutputStream(bytes));
        if(tile.block()==Blocks.air){
            var p=new DeconstructFinishCallPacket();
            p.builder=previous.lastBuilder;
            p.tile=tile;
            p.block=Blocks.copperWallLarge;
            out.b(42);
            p.write(out);
        }else{
            var p=new ConstructFinishCallPacket();
            p.builder=previous.lastBuilder;
            p.team=Team.sharded;
            p.tile=tile;
            p.block=Blocks.copperWallLarge;
            out.b(35);
            p.write(out);
        }
        return bytes.toByteArray();
    }

    static void supply(BuildTurretBuild tower,float power){
        tower.power.status=power;
        tower.liquids.set(Liquids.nitrogen,10f);
        tower.updateConsumption();
        tower.updateTile();
    }

    static void run(DataInputStream in,int kind,int mode)throws Exception{
        boolean dismantle=mode==1||mode==7||mode==9||mode==11||mode==13;
        boolean conflict=mode>=4&&mode<=6;
        var team=Team.sharded;
        var core=arena(team);
        if(conflict)Vars.state.rules.buildSpeedMultiplier=0.25f;
        var tile=Vars.world.tile(84,59);
        var wall=Blocks.copperWallLarge;
        if(dismantle)tile.setBlock(wall,team,0);
        var plans=team.data().plans;
        if(conflict)plans.addLast(new Teams.BlockPlan(tile.x,tile.y,(short)0,wall,null));

        Unit lead;
        BuildTurretBuild tower=null;
        int source=in.readInt();
        if(mode>=10){
            var site=Vars.world.tile(64,64);
            if(source!=site.pos())throw new AssertionError("tower origin");
            site.setBlock(Blocks.buildTower, team, 0);
            tower=(BuildTurretBuild)site.build;
            lead=tower.unit();
        }else{
            lead=(mode>=8?UnitTypes.poly:UnitTypes.alpha).create(team);
            lead.id=source;
            lead.set(mode==5?170f:580f,510f);
            lead.add();
            lead.updateLastPosition();
        }
        var player=Player.create();
        player.team(team);
        player.unit(lead);
        player.set(lead.x,lead.y);
        player.add();
        if(tower!=null)supply(tower,1f);
        var u=Vars.content.unit(kind).create(team);
        u.id=in.readInt();
        u.set(mode==7?392f:529f,401f);
        u.rotation=137f;
        u.add();
        u.updateLastPosition();
        u.command().command(conflict||mode==7?UnitCommand.rebuildCommand:UnitCommand.assistCommand);
        CheckAssistOrders.label=u.type.name+" pilot "+mode;
        CheckAssistOrders.mismatch=null;
        for(int t=1;t<=420;t++){
            Time.delta=1f;
            Time.update();
            Time.time=1000f+t;
            if(t==1 || (conflict||mode==2)&&t==13 ||
                mode==2&&(t==31||t==56) || mode==3&&t==37){
                lead.clearBuilding();
                if(!(conflict||mode==2)||t>=13){
                    lead.addBuild(dismantle||conflict||mode==3&&t>=37?
                        new BuildPlan(tile.x,tile.y):new BuildPlan(tile.x,tile.y,0,wall));
                }
                lead.updateBuilding=mode!=6&&!(mode==2&&t==31);
            }
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            // In conflict cases the request is visible before the player
            // contributes. This separates AI cancellation from demolition.
            var previous=tile.build instanceof ConstructBuild b?b:null;
            if(tower!=null)supply(tower,mode>=12&&t>=20&&t<70?0f:1f);
            else if(!conflict)lead.updateBuildLogic();
            if(t==1)arc.math.Mathf.rand.setSeed(1111);
            u.update();
            CheckAssistOrders.tick=t;
            CheckAssistOrders.sample(in,u,tile,core);
            if(tower==null&&(t==60||t==360)){
                try {
                    CheckPlayerSites.snapshot(in,tile,tile.build instanceof ConstructBuild b?b:null);
                } catch(AssertionError e) {
                    if(CheckAssistOrders.mismatch==null)
                        CheckAssistOrders.mismatch=CheckAssistOrders.label+" t="+t+" "+e.getMessage();
                }
            }
            var rust=CheckBuildTower.data(in);
            var jar=finish(previous,tile);
            if(!java.util.Arrays.equals(rust,jar)&&CheckAssistOrders.mismatch==null)
                CheckAssistOrders.mismatch=CheckAssistOrders.label+" t="+t+" finish Oxide="+
                    java.util.HexFormat.of().formatHex(rust)+" JAR="+java.util.HexFormat.of().formatHex(jar);
            var ai=(BuilderAI)delegate.get(u.command());
            compare(in,"primary",ai.following==lead);
            compare(in,"player",ai.assistFollowing==lead);
            boolean removing=u.buildPlan()!=null&&u.buildPlan().breaking;
            compare(in,"dismantling",removing);
            if(conflict){
                if(in.readUnsignedByte()!=plans.size&&CheckAssistOrders.mismatch==null)
                    CheckAssistOrders.mismatch=CheckAssistOrders.label+" t="+t+" team plans="+plans.size;
                if(plans.isEmpty())conflicts++;
            }
            samples++;
            if(ai.following==lead)locked++;
            if(removing)breaking++;
        }
        if(CheckAssistOrders.mismatch!=null){
            CheckAssistOrders.errors++;
            System.err.println(CheckAssistOrders.mismatch);
        }
        if(tile.block()==(dismantle||mode==3?Blocks.air:wall))goals++;
        player.remove();
        if(tower!=null)tower.remove();
        else if(lead.isAdded())lead.remove();
        u.remove();
        core.remove();
        if(tile.build!=null)tile.build.remove();
    }

    static int other, towers;
    static void contest(DataInputStream in, int i)throws Exception{
        var team=Team.sharded;
        var core=arena(team);
        int count=in.readUnsignedByte();
        if(count!=new int[]{2,4,5,6,9,12}[i/12])throw new AssertionError("candidate count "+count);
        var candidates=new Unit[count];
        for(int j=0;j<count;j++){
            var worker=UnitTypes.poly.create(team);
            candidates[j]=worker;
            worker.id=in.readInt();
            int x=in.readShort(), y=in.readShort();
            worker.set(x*8f,y*8f+24f);
            worker.add();
            worker.addBuild(new BuildPlan(x,y,0,Blocks.copperWallLarge));
            Build.beginPlace(worker,Blocks.copperWallLarge,team,x,y,0,null);
            if(!worker.activelyBuilding()||!(Vars.world.build(x,y) instanceof
                mindustry.world.blocks.ConstructBlock.ConstructBuild))
                throw new AssertionError("missing project "+i+"/"+j);
        }
        var u=UnitTypes.poly.create(team);
        u.id=in.readInt();
        u.set(540f,545f);
        u.rotation=137f;
        u.add();
        u.updateLastPosition();
        u.command().command(UnitCommand.assistCommand);
        Time.delta=1f;
        Time.update();
        Time.time=1001f;
        Groups.unit.updatePhysics();
        Vars.state.teams.updateTeamStats();
        arc.math.Mathf.rand.setSeed(1111);
        u.update();
        var ai=(BuilderAI)delegate.get(u.command());
        int rust=in.readInt();
        if(ai.following==null||ai.following.id!=rust){
            CheckAssistOrders.errors++;
            System.err.println("contest "+i+" Oxide="+rust+" JAR="+
                (ai.following==null?"-":ai.following.id));
        }
        var nearest=candidates[0];
        for(var worker:candidates)if(worker.dst2(u)<nearest.dst2(u))nearest=worker;
        if(nearest!=ai.following)other++;

        var site=Vars.world.tile(64,64);
        site.setBlock(Blocks.buildTower,team,0);
        var tower=(BuildTurretBuild)site.build;
        for(int t=0;t<2;t++){
            Time.time+=1f;
            supply(tower,1f);
        }
        int choice=tower.unit().buildPlan()==null?-1:tower.unit().buildPlan().tile().pos();
        int expected=in.readInt();
        if(choice!=-1)towers++;
        if(choice!=expected){
            CheckAssistOrders.errors++;
            System.err.println("tower contest "+i+" Oxide="+expected+" JAR="+choice);
        }
        tower.remove();
        u.remove();
        for(var worker:candidates){
            worker.buildPlan().tile().build.remove();
            worker.remove();
        }
        core.remove();
    }

    static int scans, immediate;
    static void clock(DataInputStream in,int kind,long seed,int start)throws Exception{
        Time.clear();
        Time.time=start;
        var team=Team.crux;
        var core=arena(team);
        var tile=Vars.world.tile(84,59);
        var worker=UnitTypes.poly.create(team);
        worker.id=in.readInt();
        worker.set(580f,510f);
        worker.add();
        worker.addBuild(new BuildPlan(tile.x,tile.y,0,Blocks.copperWallLarge));
        Build.beginPlace(worker,Blocks.copperWallLarge,team,tile.x,tile.y,0,null);

        arc.math.Mathf.rand.setSeed(seed);
        var u=Vars.content.unit(kind).create(team);
        u.id=in.readInt();
        u.set(529f,401f);
        u.rotation=137f;
        u.add();
        u.updateLastPosition();
        for(var m:u.mounts)m.reload=1000000f;
        if(!(u.controller() instanceof BuilderAI ai))throw new AssertionError(u.controller());
        CheckAssistOrders.label=u.type.name+" scan "+seed+" at "+start;
        CheckAssistOrders.mismatch=null;
        for(int t=1;t<=40;t++){
            Time.delta=1f;
            Time.update();
            Time.time=start+t;
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            u.update();
            CheckAssistOrders.tick=t;
            CheckAssistOrders.sample(in,u,tile,core);
            compare(in,"partner",ai.following==worker);
            if(t==1&&ai.following==worker)immediate++;
            scans++;
        }
        if(CheckAssistOrders.mismatch!=null){
            CheckAssistOrders.errors++;
            System.err.println(CheckAssistOrders.mismatch);
        }
        worker.remove();
        u.remove();
        core.remove();
        if(tile.build!=null)tile.build.remove();
    }

    static void reach(Path folder)throws Exception{
        int trials=0, accepted=0;
        var team=Team.sharded;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(folder.resolve("assist-range.bin"))))){
            while(in.available()>0){
                var type=Vars.content.unit(in.readShort());
                boolean stopped=in.readBoolean(),free=in.readBoolean();
                float extra=in.readFloat();
                Time.clear();
                var core=arena(team);
                var worker=UnitTypes.poly.create(team);
                worker.id=in.readInt();
                worker.set(580f,510f);
                worker.add();
                worker.addBuild(new BuildPlan(84,59,0,Blocks.copperWallLarge));
                Vars.state.rules.buildCostMultiplier=free?0f:1f;
                Build.beginPlace(worker,Blocks.copperWallLarge,team,84,59,0,null);
                var site=(ConstructBuild)Vars.world.build(84,59);
                Vars.state.rules.buildCostMultiplier=1f;
                var u=type.create(team);
                u.id=in.readInt();
                u.set(site.x-(type.buildRange+extra),site.y);
                u.add();
                u.updateLastPosition();
                u.command().command(UnitCommand.assistCommand);
                if(stopped)u.apply(StatusEffects.unmoving,60f);
                Time.delta=1f;
                Time.update();
                Time.time=1001f;
                Groups.unit.updatePhysics();
                Vars.state.teams.updateTeamStats();
                // Use the same due scan as the contests. Other initial
                // phases defer the scan and do not test the range rule.
                arc.math.Mathf.rand.setSeed(1111);
                u.update();
                if((u.speed()==0)!=stopped || (site.buildCost==0)!=free)throw new AssertionError("mobility setup");
                var ai=(BuilderAI)delegate.get(u.command());
                float x=in.readFloat(),y=in.readFloat();
                if(x!=u.x||y!=u.y)throw new AssertionError(type+" id="+u.id+" Rust "+x+","+y+" Java "+u.x+","+u.y);
                if(ai.following==worker)accepted++;
                if(in.readBoolean()!=(ai.following==worker)){
                    CheckAssistOrders.errors++;
                    System.err.println("reach "+type+" stopped="+stopped+" free="+free+" extra="+extra+" JAR="+(ai.following==worker));
                }
                trials++;
                u.remove();
                worker.remove();
                site.remove();
                core.remove();
            }
        }
        System.out.println("Assistance reach cases="+trials+" accepted="+accepted);
        if(trials!=224||accepted!=107)throw new AssertionError("unexpected reach decisions");
    }

    static void checkAll(Path folder)throws Exception{
        // The server's completion listener removes overlapping team plans.
        Vars.logic=new mindustry.core.Logic();
        delegate=CommandAI.class.getDeclaredField("commandController");
        delegate.setAccessible(true);
        reach(folder);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(folder.resolve("lead-orders.bin"))))){
            for(int kind:new int[]{5,21,22,24,36})
                for(int mode=0;mode<14;mode++)run(in,kind,mode);
            for(int i=0;i<72;i++)contest(in,i);
            for(int kind:new int[]{35,36,37,58,59,60})
                for(int seed:new int[]{1,2,3,7,21,322,1111,1609})
                    for(int start:new int[]{0,1000})clock(in,kind,seed,start);
            if(in.read()!=-1)throw new AssertionError("trailing pilot data");
        }
        System.out.println("Builder pilots samples="+samples+" locked="+locked+" breaking="+breaking+
            " goals="+goals+" cancelled="+conflicts+" contests=72 nonNearest="+other+" towers="+towers+
            " snapshots="+CheckPlayerSites.snapshots+" packets="+packets+" players="+credited+" scans="+scans+" immediate="+immediate);
        if(samples!=29400||locked!=4648||breaking!=1659||goals!=61||conflicts!=3292||
            other!=61||towers!=61||CheckPlayerSites.snapshots!=41||packets!=68||credited!=57||
            scans!=3840||immediate!=48)throw new AssertionError("pilot coverage");
    }
}
