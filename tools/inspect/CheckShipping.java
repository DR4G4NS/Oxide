import arc.Events;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.type.*;
import mindustry.ui.dialogs.CheckResearchView;
import mindustry.world.Tile;
import mindustry.world.blocks.campaign.LandingPad.LandingPadBuild;
import mindustry.world.blocks.campaign.LaunchPad.LaunchPadBuild;

/** Replay host-side sector statistics and physical launches and arrivals.
 * The desktop and dedicated server consume identical Rust save/sync bodies. */
public final class CheckShipping {
    static Sector live, west, east;
    static int tick, calls, landing, exports, ticks, bodies, syncs;
    static boolean legacy;

    static void eq(String field, int rust, int jar) {
        if(rust!=jar) throw new AssertionError("legacy="+legacy+" t="+tick+" "+field+" Rust="+rust+" JAR="+jar);
    }

    static void init() throws Exception {
        Vars.state=new GameState();
        Vars.state.set(GameState.State.playing);
        Vars.indexer=new mindustry.ai.BlockIndexer();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        var saves=CheckResearchView.saves();
        live=CheckCampaign.sector("serpulo-170");
        west=CheckCampaign.sector("serpulo-64");
        east=CheckCampaign.sector("serpulo-100");
        for(var base:new Sector[]{live,west,east}){
            base.info=new SectorInfo();
            base.save=saves.new SaveSlot(new arc.files.Fi("unused.msav"));
            base.info.hasCore=true;
            base.info.storageCapacity=155;
            base.info.waves=base.info.attack=false;
        }
        Vars.state.rules.sector=live;
        live.planet.campaignRules.legacyLaunchPads=legacy;
        Time.time=0;
        Time.setInternalTime(0);
        Time.delta=1;
    }

    static void step() {
        ticks++;
        Vars.state.updateId++;
        live.info.update();
        Time.time++;
        Time.setInternalTime(Time.time);
        Groups.all.update(e->e instanceof LaunchPayload);
        Groups.updatePooling();
    }

    static void stats(DataInputStream in, Item item) throws IOException {
        var info=live.info;
        for(var map:java.util.List.of(info.production,info.rawProduction,info.export,info.imports)){
            float rate=map.containsKey(item)?map.get(item).mean:0f;
            CheckTerrain.equal("flow "+item+" legacy="+legacy+" t="+tick, in.readFloat(),rate);
        }
    }

    static void body(DataInputStream in, Building build) throws IOException {
        CheckDucts.check(in,build,tick);
        bodies++;
        if(tick%120==0)syncs++;
    }

    static void launch(DataInputStream in) throws Exception {
        init();
        var pad=(LaunchPadBuild)CheckPads.place(in.readInt(),426);
        pad.launchCounter=1199;
        pad.power.status=1;
        for(tick=1;tick<=3900;tick++){
            if(tick==1||tick==1500)live.info.destination=west;
            if(tick==110)live.info.destination=east;
            step();
            if((tick-1)%1200==0){
                pad.items.set(Items.copper,70);
                pad.items.set(Items.lead,30);
                live.info.handleProduction(Items.copper,36);
                live.info.handleCoreItem(Items.copper,-30);
                live.info.handleProduction(Items.lead,95);
                live.info.handleCoreItem(Items.lead,110);
            }
            pad.update();
            body(in,pad);
            for(var item:new Item[]{Items.copper,Items.lead}){
                stats(in,item);
                eq("west "+item,in.readInt(),west.info.items.get(item));
                eq("east "+item,in.readInt(),east.info.items.get(item));
            }
        }
    }

    static void land(DataInputStream in) throws Exception {
        init();
        for(var donor:new Sector[]{east,west}){
            donor.info.destination=live;
            donor.info.waves=(donor==east);
            var supply=new SectorInfo.ExportStat();
            supply.mean=donor==east?5f:15f;
            donor.info.export.put(Items.copper,supply);
        }
        var pads=new LandingPadBuild[3];
        for(int i=0;i<pads.length;i++){
            pads[i]=(LandingPadBuild)CheckPads.place(in.readInt(),428);
            pads[i].priority=in.readInt();
        }
        for(tick=1;tick<=2160;tick++){
            step();
            for(var pad:pads){
                if(tick==1||tick%500==0){
                    pad.liquids.clear();
                    pad.liquids.add(Liquids.water,3000);
                }
                if(tick%100==0)pad.items.clear();
                pad.config=(pad==pads[1]&&tick>=301&&tick<500)?null:Items.copper;
            }
            landing=-1;
            for(var pad:pads)pad.update();
            eq("landing RPC",in.readInt(),landing);
            for(var pad:pads)body(in,pad);
            CheckTerrain.equal("timer "+tick,in.readFloat(),live.info.importCooldownTimers.get(Items.copper,0f));
            stats(in,Items.copper);
        }
    }

    static void source(Sector sector,int start,float net,float sent){
        sector.info.items.set(Items.copper,start);
        var outgoing=new SectorInfo.ExportStat();
        outgoing.mean=sent;
        sector.info.export.put(Items.copper,outgoing);
        var production=new SectorInfo.ExportStat();
        production.mean=net;
        sector.info.production.put(Items.copper,production);
    }

    static void turns(DataInputStream in) throws Exception {
        init();
        eq("turn duration",7200,(int)Vars.turnDuration);
        var core=Vars.world.tile(12,12);
        core.setBlock(Blocks.coreShard,Team.sharded,0);
        core.build.onProximityUpdate();
        Team.sharded.items().set(Items.copper,3860);
        Blocks.advancedLaunchPad.clearUnlock();
        for(boolean granted:new boolean[]{false,true}){
            if(granted)Blocks.advancedLaunchPad.unlock();
            for(int id=426;id<=429;id++){
                var block=Vars.content.block(id);
                eq("visible "+block,in.readBoolean()?1:0,block.isPlaceable()?1:0);
            }
        }
        var other=CheckCampaign.sector("erekir-10");
        other.info=new SectorInfo();
        other.save=CheckResearchView.saves().new SaveSlot(new arc.files.Fi("unused.msav"));
        other.info.hasCore=true;
        other.info.storageCapacity=100;
        other.info.waves=other.info.attack=false;
        west.info.destination=live;
        east.info.destination=west;
        source(west,40,-0.25f,0.6f);
        source(east,5,1.3f,0.1f);
        source(other,0,2f,0f);
        for(tick=1;tick<=6;tick++){
            east.info.waves=tick<3;
            Vars.universe.runTurn();
            eq("turn live stock",in.readInt(),Team.sharded.items().get(Items.copper));
            for(var base:new Sector[]{west,east,other}){
                eq("turn stock "+base.id,in.readInt(),base.info.items.get(Items.copper));
                CheckTerrain.equal("turn rate "+base.id,in.readFloat(),base.info.getExport(Items.copper));
            }
        }
    }

    static int attacks, updates;

    static void invasions(DataInputStream in) throws Exception {
        init();
        var saves = CheckResearchView.saves();
        for(var site:Planets.serpulo.sectors) site.save=null;
        var ids=new String[]{"serpulo-27","serpulo-0","serpulo-13","serpulo-263","serpulo-54",
            "serpulo-75","serpulo-1","serpulo-170","erekir-10"};
        var sites=new Sector[ids.length];
        for(int i=0;i<sites.length;i++){
            var site=sites[i]=CheckCampaign.sector(ids[i]);
            site.save=saves.new SaveSlot(new arc.files.Fi("unused.msav"));
            site.info=new SectorInfo();
            site.info.hasCore=true;
            site.info.hasSpawns=i!=6;
            site.info.waves=site.info.attack=false;
            site.info.wave=15+i*3;
            site.info.winWave=30-i;
        }
        var game=Vars.state;
        game.rules.sector=sites[0];
        game.rules.waves=game.rules.attackMode=false;
        game.wave=15;
        game.rules.winWave=30;
        Events.on(EventType.SectorInvasionEvent.class,event->attacks++);
        arc.math.Mathf.rand.setSeed(90112);
        for(tick=1;tick<=420;tick++){
            Planets.serpulo.campaignRules.sectorInvasion=tick<111||tick>149;
            if(tick%60==1){
                for(var site:sites) if(site.isAttacked()){
                    if(site.isBeingPlayed()){
                        game.wave=site.info.winWave=game.rules.winWave;
                        game.rules.waves=false;
                    }
                    site.info.wave=site.info.winWave;
                    site.info.waves=false;
                }
            }
            int previous=updates;
            Vars.universe.runTurn();
            eq("live rules",in.readBoolean()?1:0,updates-previous);
            for(var site:sites){
                boolean active=site.isBeingPlayed();
                eq(site+" minutes",in.readInt(),(int)site.info.minutesCaptured);
                eq(site+" goal",in.readInt(),active?game.rules.winWave:site.info.winWave);
                eq(site+" waves",in.readBoolean()?1:0,(active?game.rules.waves:site.info.waves)?1:0);
                eq(site+" attack",in.readBoolean()?1:0,(active?game.rules.attackMode:site.info.attack)?1:0);
            }
            eq("rng",Float.floatToIntBits(in.readFloat()),Float.floatToIntBits(arc.math.Mathf.rand.nextFloat()));
        }
    }

    static int reads, trials, deliveries;
    static final java.util.Map<String,Integer> errors = new java.util.TreeMap<>();

    static void compare(String field, float rust, float jar){
        if(rust==jar)return;
        if(errors.putIfAbsent(field,0)==null)
            System.err.println("first "+field+" trial="+trials+" target="+live.id+" t="+tick+" Rust="+rust+" JAR="+jar);
        errors.merge(field,1,Integer::sum);
    }

    // Move the active base across both suppliers in Planet.sectors. Compare
    // the real timer, the first arrival, and both exports around depletion.
    static void rates(DataInputStream in) throws Exception {
        int before=calls;
        for(int mode=0;mode<3;mode++)for(int dest=0;dest<3;dest++){
            for(boolean warm:new boolean[]{false,true})for(boolean restart:new boolean[]{false,true}){
                trials++;
                for(var site:Planets.serpulo.sectors)site.save=null;
                legacy=mode!=0;
                init();
                var order=new Sector[]{west,east,live};
                live=order[dest];
                Vars.state.rules.sector=live;
                live.planet.campaignRules.sectorInvasion=false;
                Vars.state.updateId=20000+trials*1000;
                var core=Vars.world.tile(12,12);
                core.setBlock(Blocks.coreShard,Team.sharded,0);
                core.build.onProximityUpdate();
                for(int i=0;i<3;i++)if(i!=dest){
                    order[i].info.destination=live;
                    int sent=10*(i+1);
                    source(order[i],75,-sent,sent);
                }
                int pos=in.readInt();
                LandingPadBuild pad=null;
                for(tick=1;tick<=440;tick++){
                    if(tick==4){
                        if(restart){
                            for(var site:order)site.saveInfo();
                            for(var site:order)site.loadInfo();
                            Time.time=0;
                            Time.setInternalTime(0);
                        }
                        if(mode==2)live.planet.campaignRules.legacyLaunchPads=false;
                    }
                    step();
                    if(tick==2||tick==440)Vars.universe.runTurn();
                    if(tick==1&&!warm)continue;
                    if(pad==null){
                        pad=(LandingPadBuild)CheckPads.place(pos,428);
                        pad.priority=0;
                        pad.config=Items.copper;
                        pad.liquids.add(Liquids.water,3000);
                    }
                    landing=-1;
                    pad.update();
                    body(in,pad);
                    compare("arrival",in.readInt(),landing);
                    compare("import",in.readFloat(),live.info.getImportRate(live.planet,Items.copper));
                    compare("timer",in.readFloat(),live.info.importCooldownTimers.get(Items.copper,0f));
                    for(var site:order)compare("export",in.readFloat(),site.info.getExport(Items.copper));
                    reads++;
                }
            }
        }
        deliveries=calls-before;
        if(!errors.isEmpty())throw new AssertionError("depleted routes "+errors+" deliveries="+deliveries);
    }

    public static void main(String[] args) throws Exception {
        var folder=Path.of(args[0]);
        CheckRoundState.init(folder);
        arc.Core.settings.setJson(mindustry.io.JsonIO.json);
        Vars.net=new Net(null){
            public boolean active(){return true;}
            public boolean server(){return true;}
            public boolean client(){return false;}
            public void send(Object message,boolean reliable){
                if(message instanceof SetRulesCallPacket){
                    if(!reliable) throw new AssertionError("unreliable invasion");
                    updates++;
                }
                if(message instanceof LandingPadLandedCallPacket packet){
                    if(landing!=-1)throw new AssertionError("duplicate landing");
                    landing=packet.tile.pos();
                    calls++;
                }
            }
        };
        Events.on(EventType.LaunchItemEvent.class,e->exports+=e.stack.amount);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(folder.resolve("shipping.bin"))))){
            for(boolean mode:new boolean[]{true,false}){
                legacy=mode;
                launch(in);
                land(in);
                turns(in);
            }
            invasions(in);
            rates(in);
            if(in.read()!=-1)throw new AssertionError("trailing freight data");
        }
        System.out.println("OK freight build="+Version.buildString()+" ticks="+ticks+" bodies="+bodies+
            " syncs="+syncs+" exported="+exports+" arrivals="+calls+" turns=12 visibility=16 campaignTurns=420 invasions="+attacks+" live="+updates+
            " depletion="+trials+" readouts="+reads+" deliveries="+deliveries);
    }
}
