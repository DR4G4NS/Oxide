import arc.math.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.io.*;
import mindustry.world.blocks.campaign.LaunchPad.LaunchPadBuild;

/** Run the real pad, save serializer, world reset and payload expiry. */
public final class CheckLaunchPayload {
    static int scenario, tick, samples, saves, reads;
    static boolean legacy;
    static final Map<String,Integer> mismatches=new LinkedHashMap<>();
    static void check(String key,long rust,long jar){
        if(rust!=jar && mismatches.merge(key,1,Integer::sum)==1){
            System.err.println("legacy="+legacy+" case="+scenario+" tick="+tick+" "+key+" Rust="+rust+" JAR="+jar);
        }
    }

    static void archive(DataInputStream in)throws Exception {
        var rust=in.readNBytes(in.readInt());
        if(Groups.all.count(e->e instanceof LaunchPayload)!=1)throw new AssertionError("missing payload");
        // Entity IDs are allocated by the runtime. Associate the one live
        // payload with its peer before comparing the complete native region.
        var pod=(LaunchPayload)Groups.all.find(e->e instanceof LaunchPayload);
        pod.id(java.nio.ByteBuffer.wrap(rust).getInt(9));
        var bytes=new ByteArrayOutputStream();
        var writer=SaveIO.getSaveWriter();
        writer.writeWorldEntities(new DataOutputStream(bytes));
        var actual=bytes.toByteArray();
        if(!Arrays.equals(rust,actual))throw new AssertionError("entity mismatch at "+Arrays.mismatch(rust,actual)
            +" Rust="+HexFormat.of().formatHex(rust)+" JAR="+HexFormat.of().formatHex(actual));
        saves++;
        if(scenario==1 || scenario==2 || scenario==5){
            var live=CheckShipping.live;
            // Reset on a live save removes its entities before replacing
            // the GameState. A cold read has no previous sector to credit.
            if(scenario==5)Vars.state.rules.sector=null;
            Groups.clear();
            Groups.updatePooling();
            Vars.state.rules.sector=live;
            var input=new DataInputStream(new ByteArrayInputStream(rust));
            writer.readWorldEntities(input,EntityMapping.idMap,new SaveReadState(Vars.world.makeSectorContext(live)));
            if(input.read()!=-1)throw new AssertionError("trailing native launch data");
            if(scenario==2)live.info.destination=CheckShipping.east;
            reads++;
        }
    }

    static void run(DataInputStream in)throws Exception{
        Vars.state.rules.sector=null;
        Groups.clear();
        Groups.updatePooling();
        CheckShipping.legacy=legacy;
        CheckShipping.init();
        var info=CheckShipping.live.info;
        if(scenario!=3)info.destination=CheckShipping.west;
        var pad=(LaunchPadBuild)CheckPads.place(6<<16|8,426);
        if(scenario==4)pad.team=Team.crux;
        pad.launchCounter=1199;
        pad.power.status=1;
        pad.items.set(Items.copper,55);
        pad.items.set(Items.lead,45);
        Mathf.rand.setSeed(4400+scenario);
        for(tick=1;tick<=192;tick++){
            CheckShipping.step();
            if(tick==1)pad.update();
            if(tick==1 || tick==96){
                info.handleProduction(Items.copper,120);
                info.handleProduction(Items.lead,120);
            }
            if(tick==32)archive(in);
            check("flying",in.readInt(),Groups.all.count(e->e instanceof LaunchPayload));
            for(var item:List.of(Items.copper,Items.lead)){
                check("west",in.readInt(),CheckShipping.west.info.items.get(item));
                check("east",in.readInt(),CheckShipping.east.info.items.get(item));
                check("rate",in.readInt(),Float.floatToIntBits(info.getExport(item)));
            }
            check("random",in.readLong(),new Rand(Mathf.rand.seed0,Mathf.rand.seed1).nextLong());
            samples++;
        }
    }

    public static void main(String[] args)throws Exception{
        var folder=Path.of(args[0]);
        CheckRoundState.init(folder);
        arc.Core.settings.setJson(JsonIO.json);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(folder.resolve("pods.bin"))))){
            for(var mode:new boolean[]{true,false}){
                legacy=mode;
                for(scenario=0;scenario<6;scenario++)run(in);
            }
            if(in.read()!=-1 || !mismatches.isEmpty())throw new AssertionError("launch payloads "+mismatches);
        }
        System.out.println("OK launch payloads build="+Version.buildString()+" ticks="+samples+" saves="+saves+" reads="+reads);
    }
}
