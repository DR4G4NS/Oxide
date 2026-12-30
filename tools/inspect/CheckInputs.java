import arc.math.Mathf;
import arc.struct.Queue;
import arc.util.Time;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.content.Planets;
import mindustry.core.*;
import mindustry.entities.units.BuildPlan;
import mindustry.game.Team;
import mindustry.logic.LAccess;
import mindustry.gen.*;
import mindustry.io.TypeIO;
import mindustry.net.Administration.Config;
import mindustry.world.Block;
import mindustry.world.Tile;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Submit client packets to NetServer and observe building and weapon
 * updates together, including the synchronized player and all mount bytes. */
public final class CheckInputs {
    static int cases,ticks,accepted,equal,ignored,shots,during,quiet,finished;
    static int nearSensors,playerSensors,headlessPings;
    static final int id=810;
    static void receive(DataInputStream in,Player player,boolean breaking,Block block,boolean near)throws Exception{
        int seq=in.readInt(),who=in.readInt();
        boolean dead=in.readBoolean();
        float x=in.readFloat(),y=in.readFloat(),mx=in.readFloat(),my=in.readFloat();
        float angle=in.readFloat(),base=in.readFloat(),vx=in.readFloat(),vy=in.readFloat();
        boolean boost=in.readBoolean(),fire=in.readBoolean(),chat=in.readBoolean(),build=in.readBoolean();
        int selected=in.readShort(),rotation=in.readInt();
        var plans=new Queue<BuildPlan>();
        plans.add(breaking?new BuildPlan(72,59):new BuildPlan(72,59,0,block));
        int prior=player.con.lastReceivedClientSnapshot;
        player.con.lastReceivedClientTime=Time.millis()-3000;
        NetServer.clientSnapshot(player,seq,who,dead,x,y,mx,my,angle,base,vx,vy,null,
            boost,fire,chat,build,selected<0?null:Vars.content.block(selected),rotation,plans,in.readFloat(),in.readFloat(),in.readFloat(),in.readFloat());
        player.unit().snapSync();
        if(near){
            if(player.con.lastReceivedClientSnapshot!=seq || who==id)throw new AssertionError("mismatched unit did not update aim");
        }else if(player.con.lastReceivedClientSnapshot==seq){
            accepted++;
            if(seq==prior)equal++;
            if(who!=id || dead)ignored++;
        }
    }

    static void wire(String label,DataInputStream in,byte[] actual)throws Exception{
        byte[] expected=in.readNBytes(in.readUnsignedShort());
        if(!Arrays.equals(expected,actual)){
            var hex=HexFormat.of();
            CheckForce.mismatch(label,hex.formatHex(expected),hex.formatHex(actual));
        }
    }
    static void run(DataInputStream in)throws Exception{
        int kind=in.readShort();
        boolean breaking=in.readBoolean();
        boolean erekir=kind>=58&&kind<=60;
        int coreId=erekir?kind-58+342:339;
        var target=Vars.content.block(erekir?236:217);
        CheckForce.seen.clear();
        Groups.clear();
        Time.clear();
        Time.time=0;
        Time.setInternalTime(0);
        Vars.state=new GameState();
        Vars.state.set(GameState.State.playing);
        Vars.state.rules.waves=false;
        Vars.state.rules.enemyCoreBuildRadius=0;
        Vars.state.rules.planet=erekir?Planets.erekir:Planets.serpulo;
        Vars.state.rules.env=Vars.state.rules.planet.defaultEnv;
        Vars.indexer=new BlockIndexer();
        for(int y=0;y<144;y++)for(int x=0;x<144;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        if(kind==30)for(int y=53;y<=59;y++)for(int x=57;x<=63;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,22,0,0));
        var team=Team.sharded;
        var cell=Vars.world.tile(72,59);
        var base=Vars.world.tile(20,20);
        base.setBlock(Vars.content.block(coreId),team,0);
        var core=(CoreBuild)base.build;
        Vars.state.teams.registerCore(core);
        Vars.indexer.addIndex(base);
        core.storageCapacity=core.block.itemCapacity;
        for(var item:Vars.content.items())core.items.set(item,500);
        if(breaking)cell.setBlock(target,team,0);
        var p=Player.create();
        p.id=7;
        p.name="authority";
        p.team(team);
        p.color.set(0x20a5ccff);
        p.con=new CheckPlayerMotion.Local();
        p.con.player=p;
        p.add();
        var unit=Vars.content.unit(kind).create(team);
        unit.id=id;
        unit.set(480,445);
        unit.add();
        p.unit(unit);
        Groups.unit.updatePhysics();
        Vars.state.teams.updateTeamStats();
        Mathf.rand.setSeed(1111);
        var indices=new int[in.readUnsignedByte()];
        for(int j=0;j<indices.length;j++)indices[j]=in.readUnsignedByte();
        int previous=0;
        for(int tick=1;tick<=480;tick++){
            CheckForce.label="kind="+kind+" break="+breaking+" tick="+tick;
            Time.delta=1f;
            Time.update();
            Vars.state.updateId++;
            boolean sample=in.readBoolean();
            if(sample)receive(in,p,breaking,target,false);
            if(!unit.isRemote())throw new AssertionError("expected a remote player");
            p.x=unit.x;
            p.y=unit.y;
            unit.update();
            if(unit.dead)throw new AssertionError(CheckForce.label+" unexpectedly lost pilot");
            var site=cell.build instanceof ConstructBuild b?b:null;
            CheckForce.same("sequence",in.readInt(),p.con.lastReceivedClientSnapshot);
            for(var key:new LAccess[]{LAccess.cameraX,LAccess.cameraY,LAccess.cameraWidth,LAccess.cameraHeight,
                    LAccess.selectedRotation,LAccess.shootX,LAccess.shootY,LAccess.shooting,LAccess.buildX,LAccess.buildY,
                    LAccess.controlled,LAccess.boosting,LAccess.mining}){
                playerSensors++;
                CheckForce.same(key.name(),in.readFloat(),(float)unit.sense(key));
            }
            for(var key:new LAccess[]{LAccess.selectedBlock,LAccess.building,LAccess.breaking}){
                Object object=unit.senseObject(key);
                int code=object==null?-1:object instanceof Block b?b.id:((Building)object).pos();
                playerSensors++;
                CheckForce.same(key.name(),in.readInt(),code);
            }
            CheckForce.same("x",in.readFloat(),unit.x);
            CheckForce.same("y",in.readFloat(),unit.y);
            CheckForce.same("vx",in.readFloat(),unit.vel.x);
            CheckForce.same("vy",in.readFloat(),unit.vel.y);
            CheckForce.same("angle",in.readFloat(),unit.rotation);
            CheckForce.same("aimX",in.readFloat(),unit.aimX);
            CheckForce.same("aimY",in.readFloat(),unit.aimY);
            CheckForce.same("building",in.readBoolean()?1:0,unit.updateBuilding?1:0);
            CheckForce.same("block",in.readShort(),cell.block().id);
            CheckForce.same("site",in.readFloat(),site==null?0:site.progress);
            int total=0;
            for(int i:indices){
                var m=unit.mounts[i];
                CheckForce.same("shots "+i,in.readInt(),m.totalShots);
                CheckForce.same("reload "+i,in.readFloat(),m.reload);
                total+=m.totalShots;
            }
            int fired=total-previous;
            previous=total;
            shots+=fired;
            if(site!=null && unit.updateBuilding)during+=fired;
            if(!sample)quiet+=fired;
            var bytes=new ByteArrayOutputStream();
            var out=new Writes(new DataOutputStream(bytes));
            TypeIO.writeMounts(out,unit.mounts);
            wire("mounts",in,bytes.toByteArray());
            bytes.reset();
            p.writeSync(out);
            wire("player",in,bytes.toByteArray());
            ticks++;
        }
        if(cell.block().id==(breaking?0:target.id))finished++;
        for(int i=0;i<5;i++){
            receive(in,p,breaking,target,true);
            nearSensors+=2;
            CheckForce.same("nearX",in.readFloat(),(float)unit.sense(LAccess.shootX));
            CheckForce.same("nearY",in.readFloat(),(float)unit.sense(LAccess.shootY));
        }
        // The headless process has no local control player to display a ping.
        Player local=Vars.player;
        Vars.player=null;
        try{
            mindustry.input.InputHandler.pingLocation(p,337f,126f,"site");
            if(p.isPinging() || !Double.isNaN(unit.sense(LAccess.pingX)) || !Double.isNaN(unit.sense(LAccess.pingY)) ||
                    unit.senseObject(LAccess.pingText)!=null)throw new AssertionError("local player ping leaked into the server");
            headlessPings++;
        }finally{
            Vars.player=local;
        }
        p.clearUnit();
        cases++;
    }

    static void chat(Path dir)throws Exception{
        Player sender=Player.create();
        sender.id=1;
        sender.name="Ωxide 🌋";
        sender.color.set(0x20a5ccff);
        var packet=new SendMessageCallPacket2();
        packet.playersender=sender;
        packet.unformatted="hello";
        packet.message=Vars.netServer.chatFormatter.format(sender,packet.unformatted);
        var bytes=new ByteArrayOutputStream();
        packet.write(new Writes(new DataOutputStream(bytes)));
        byte[] rust=Files.readAllBytes(dir.resolve("input-chat.bin"));
        if(!Arrays.equals(bytes.toByteArray(),rust))throw new AssertionError(
            "chat bytes differ at "+Arrays.mismatch(rust,bytes.toByteArray())+" of "+rust.length);
    }

    public static void main(String[] args)throws Exception{
        mindustry.graphics.CacheLayer.init();
        CheckBuilderOrders.setup();
        Vars.netServer=new NetServer();
        Config.strict.set(false);
        chat(Path.of(args[0]));
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"input.bin"))))){
            while(in.available()>0)run(in);
        }
        if(CheckForce.errors!=0)throw new AssertionError("input mismatches "+CheckForce.errors);
        CheckPilotLift.compare(Path.of(args[0]));
        CheckPilotLanding.compare(Path.of(args[0]));
        System.out.printf("OK inputs build=%s cases=%d ticks=%d accepted=%d equal=%d ignored=%d shots=%d during=%d quiet=%d finished=%d playerSensors=%d near=%d headlessPings=%d%n",
            Version.buildString(),cases,ticks,accepted,equal,ignored,shots,during,quiet,finished,playerSensors,nearSensors,headlessPings);
    }
}
