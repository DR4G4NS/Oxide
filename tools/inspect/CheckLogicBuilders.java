import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.net.Packet;
import mindustry.world.*;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Official unit-control instructions, live builder updates and packet codecs. */
public final class CheckLogicBuilders {
    static int ticks,errors,cases,frames;
    static LVar number(double n){var v=new LVar("n");v.setnum(n);return v;}
    static LVar object(Object o){var v=new LVar("o");v.setobj(o);return v;}
    static void issue(LExecutor exec,LUnitControl cmd,double x,double y,Object block,LVar config){
        new LExecutor.UnitControlI(cmd,number(x),number(y),object(block),number(block==Blocks.sorter?0:-1),config).run(exec);
    }

    static void packet(DataInputStream in,Unit u,Tile tile,Block block)throws Exception{
        int kind=in.readUnsignedByte();
        byte[] raw=in.readNBytes(in.readInt());
        var bytes=new ByteArrayInputStream(raw);
        Packet packet=switch(kind){
            case 0->new BeginPlaceCallPacket();
            case 1->new ConstructFinishCallPacket();
            case 2->new BeginBreakCallPacket();
            case 3->new DeconstructFinishCallPacket();
            default->throw new AssertionError("invalid packet");
        };
        packet.read(Reads.get(new DataInputStream(bytes)),raw.length);
        packet.handled();
        var buf=new ByteArrayOutputStream();
        packet.write(Writes.get(new DataOutputStream(buf)));
        boolean valid=bytes.available()==0&&Arrays.equals(raw,buf.toByteArray());
        if(packet instanceof BeginPlaceCallPacket p)
            valid &= p.unit==u&&p.team==u.team&&p.result==block&&p.x==tile.x&&p.y==tile.y;
        if(packet instanceof BeginBreakCallPacket p)
            valid &= p.unit==u&&p.team==u.team&&p.x>=tile.x&&p.x<=tile.x+1&&p.y>=tile.y&&p.y<=tile.y+1;
        if(packet instanceof ConstructFinishCallPacket p)
            valid &= p.builder==u&&p.team==u.team&&p.block==block&&p.tile==tile
                &&(block!=Blocks.sorter||p.config==Items.lead);
        if(packet instanceof DeconstructFinishCallPacket p)
            valid &= p.builder==u&&p.block==block&&p.tile==tile;
        if(!valid)throw new AssertionError(CheckBuilderOrders.label+" "+packet.getClass().getSimpleName()+" "+Arrays.toString(raw)+" -> "+buf);
        frames++;
    }

    static void run(DataInputStream in)throws Exception{
        int kind=in.readShort(),mode=in.readUnsignedByte();
        Team team=Team.get(in.readUnsignedByte());
        Time.clear();
        Time.time=0;
        Groups.clear();
        Vars.state=new GameState();
        var rules=Vars.state.rules;
        rules.unitCap=1000;
        rules.waves=false;
        rules.enemyCoreBuildRadius=0;
        rules.logicUnitControl=true;
        rules.logicUnitBuild=mode!=8&&mode!=9;
        rules.logicUnitDeconstruct=mode!=13;
        rules.infiniteResources=mode==11;
        if(mode==6){
            rules.buildCostMultiplier=1.25f;
            rules.deconstructRefundMultiplier=0.75f;
            team.rules().buildSpeedMultiplier=1.25f;
        }
        Vars.indexer=new BlockIndexer();
        for(int j=0;j<144;j++)for(int i=0;i<144;i++)Vars.world.tiles.set(i,j,new Tile(i,j,33,0,0));
        var start=Vars.world.tile(20,20);
        start.setBlock(Blocks.coreShard,team,0);
        var core=(CoreBuild)start.build;
        Vars.indexer.addIndex(start);
        Vars.state.teams.registerCore(core);
        core.storageCapacity=core.block.itemCapacity;
        var processor=Vars.world.tile(35,45);
        processor.setBlock(Blocks.microProcessor,team,0);
        int tx=mode==1||mode==2||mode==11?112:72;
        var tile=Vars.world.tile(tx,59);
        var block=mode==4?Blocks.sorter:Blocks.copperWallLarge;
        boolean removing=mode>=5&&mode<=7||mode>=12;
        if(removing)tile.setBlock(block,team,0);
        for(var i:Vars.content.items())core.items.set(i,mode==3?5:mode==7?core.storageCapacity-2:500);
        var u=Vars.content.unit(kind).create(team);
        u.id=in.readInt();
        u.set(480f,445f);
        u.rotation=137f;
        u.add();
        u.updateLastPosition();
        var exec=new LExecutor();
        exec.privileged=mode==9;
        exec.team=team;
        exec.unit=object(u);
        exec.thisv=object(processor.build);
        CheckBuilderOrders.label=u.type.name+" team="+team+" mode="+mode;
        CheckBuilderOrders.mismatch=null;
        if(mode==1)issue(exec,LUnitControl.move,92,57,null,number(0));
        if(mode==12)issue(exec,LUnitControl.build,73,62,block,number(0));
        if(removing)issue(exec,LUnitControl.deconstruct,mode==7?73:72,mode==7?60:59,null,number(0));
        else issue(exec,LUnitControl.build,mode==4?72:tx+0.49,mode==4?59:59.5,block,mode==4?object(Items.lead):number(42));
        for(int t=1;t<=480;t++){
            Time.delta=1;Time.update();Time.time=t;
            if(t==193&&mode==3)core.items.set(Items.copper,500);
            if(mode==14&&t%23==0)issue(exec,LUnitControl.deconstruct,72,59,null,number(0));
            if(t==11&&mode==10)issue(exec,LUnitControl.stop,0,0,null,number(0));
            Groups.unit.updatePhysics();
            Vars.state.teams.updateTeamStats();
            u.update();
            CheckBuilderOrders.tick=t;
            CheckBuilderOrders.check(in,"x",u.x);
            CheckBuilderOrders.check(in,"y",u.y);
            CheckBuilderOrders.check(in,"vx",u.vel.x);
            CheckBuilderOrders.check(in,"vy",u.vel.y);
            CheckBuilderOrders.check(in,"rotation",u.rotation);
            CheckBuilderOrders.check(in,"elevation",u.elevation);
            CheckBuilderOrders.check(in,"plan",u.buildPlan()==null?-1:u.buildPlan().tile().pos());
            CheckBuilderOrders.check(in,"breaking",u.buildPlan()!=null&&u.buildPlan().breaking?1:0);
            CheckBuilderOrders.check(in,"block",tile.block().id);
            CheckBuilderOrders.check(in,"team",tile.team().id);
            CheckBuilderOrders.check(in,"progress",tile.build instanceof ConstructBuild c?c.progress:0f);
            CheckBuilderOrders.check(in,"items",core.items.get(Items.copper));
            ticks++;
        }
        if(CheckBuilderOrders.mismatch!=null){
            errors++;
            System.err.println(CheckBuilderOrders.mismatch);
        }
        int n=in.readInt();
        for(int j=0;j<n;j++)packet(in,u,tile,block);
        cases++;
    }

    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        Vars.logicVars=new mindustry.logic.GlobalVars();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"logic-build.bin"))))){
            while(in.available()>0)run(in);
        }
        CheckWorkCredit.check(Path.of(args[0]));
        if(errors>0)throw new AssertionError("logic builds with errors "+errors);
        System.out.println("OK logic builds build="+Version.buildString()+" cases="+cases+" ticks="+ticks+" packets="+frames);
    }
}
