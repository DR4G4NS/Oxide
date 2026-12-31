import arc.Core;
import java.io.*;
import java.nio.file.*;
import java.util.zip.InflaterInputStream;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.entities.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.net.NetworkIO;
import mindustry.world.blocks.payloads.UnitPayload;

/** Observe the state installed by NetworkIO before sending ConnectConfirm.
 * No packets or manually constructed client entities can fill in missing data. */
public final class CheckJoinEntities {
    static String file;
    static int worlds, units;
    static void require(boolean ok,String message){
        if(!ok)throw new AssertionError(file+" "+message);
    }
    static void check(Path dir,String name,Team team,boolean blue,boolean red,boolean shot,boolean all)throws Exception{
        file=name;
        byte[] bytes;
        try(var in=new InflaterInputStream(Files.newInputStream(dir.resolve(name+".net")))){
            bytes=in.readAllBytes();
        }
        var input=new ByteArrayInputStream(bytes);
        NetworkIO.loadWorld(input);
        require(input.available()==0,"trailing bytes");
        require(Vars.world.width()==144 && Vars.world.height()==144,"map dimensions");
        require(Vars.state.wave==11 && Vars.state.wavetime==77f && Vars.state.tick==913d,"round");
        boolean pilot=name.equals("join-pilot");
        require(Vars.player.team()==team && Vars.player.id==(pilot?17:1_000_001) && Vars.player.name.equals("Explorer"),"recipient");
        require(Vars.state.rules.fog!=all,"fog rules");
        var player=Vars.player;
        require(player.shooting==pilot && player.boosting==pilot && player.typing==pilot,"input");
        if(pilot){
            require(player.lastCommand!=null && player.lastCommand.id==4 && player.selectedBlock.id==216
                && player.selectedRotation==3 && player.mouseX==87.5f && player.mouseY==66f,"selection");
        }else{
            require(player.lastCommand==null && player.selectedBlock==null && player.selectedRotation==0
                && player.mouseX==0f && player.mouseY==0f,"stale player fields");
        }
        var water=Puddles.get(Vars.world.tile(10,10));
        require(water!=null && water.liquid==Liquids.water && water.amount==30f && water.x==80f && water.y==80f,"puddle");
        var fire=Fires.get(17,18);
        require(fire!=null && fire.tile==Vars.world.tile(17,18) && fire.time==0f,"fire");
        require(Groups.weather.size()==1,"weather count");
        var weather=Groups.weather.first();
        require(weather.id==901 && weather.weather.id==0 && weather.intensity==0.75f && weather.life==300f
            && weather.opacity==0.4f && weather.windVector.x==0.8f && weather.windVector.y==0.6f
            && weather.x==100f && weather.y==150f,"weather values");
        // NetworkIO filters with inFogTo, even when isSyncHidden
        // would expose a distant shooter on a later network frame.
        boolean core=blue;
        int expected=(blue?2:0)+(red?2:0)+(all?68:0);
        require(Groups.unit.size()==expected,"unit count "+Groups.unit.size()+" expected "+expected);
        for(int i=0;i<3;i++){
            var u=Groups.unit.getByID(801+i);
            require((u!=null)==(i==0?blue:red),"visibility "+(801+i));
            if(u!=null){
                require(u.type==UnitTypes.dagger && !u.spawnedByCore && u.isShooting==(i==2)
                    && u.team==(i==0?Team.sharded:Team.crux) && u.health==61f && u.shield==13f
                    && u.rotation==65f && u.flag==7.5 && u.x==8*(i==0?26:i==1?109:110) && u.y==576f,"dagger "+i);
            }
        }
        var ship=Groups.unit.getByID(2_500_017);
        require((ship!=null)==core,"core visibility");
        if(core){
            require(ship.type==UnitTypes.evoke && ship.spawnedByCore && ship.isShooting==shot
                && ship.team==Team.sharded && ship.stack.item==Items.copper && ship.stack.amount==9
                && ship.health==100f && ship.shield==1f && ship.flag==32.,"core fields");
            var hold=((Payloadc)ship).payloads();
            require(hold.size==1 && hold.first() instanceof UnitPayload p && p.unit.type==UnitTypes.dagger
                && p.unit.team==Team.sharded && p.unit.health==61f && Groups.unit.getByID(850)==null,"cargo");
        }
        if(all){
            for(int i=0;i<70;i++){
                var u=Groups.unit.getByID(1000+i);
                if(Vars.content.unit(i).constructor.get() instanceof BlockUnitc){
                    require(u==null && (i==61 || i==69),"building reference "+i);
                    continue;
                }
                require(u!=null && u.type==Vars.content.unit(i) && u.classId()==u.type.constructor.get().classId()
                    && u.team==Team.sharded && u.flag==7.5 && u.shield==13f && u.x==520f && u.y==576f,"type "+i);
            }
        }
        worlds++;
        units+=Groups.unit.size();
    }
    public static void main(String[] args)throws Exception{
        Version.init();
        Path dir=Path.of(args[0]);
        CheckWorldSave.setup(dir);
        Vars.netClient=new NetClient();
        Vars.net.setClientConnected();
        Vars.fogControl=new FogControl();
        Core.files=new arc.mock.MockFiles();
        check(dir,"join-blue",Team.sharded,true,false,false,false);
        check(dir,"join-red",Team.crux,false,true,false,false);
        check(dir,"join-shot",Team.crux,false,true,true,false);
        check(dir,"join-pilot",Team.sharded,true,false,true,false);
        check(dir,"join-all",Team.sharded,true,true,true,true);
        System.out.println("OK join entities build="+Version.buildString()+" worlds="+worlds+" units="+units+
            " types=68 blocks=2 hazards=10 weather=5");
    }
}
