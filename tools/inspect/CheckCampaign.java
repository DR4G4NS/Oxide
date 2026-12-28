import arc.Events;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.Objects;
import mindustry.Vars;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.*;
import mindustry.game.EventType.*;
import mindustry.gen.ResearchedCallPacket;
import mindustry.io.*;
import mindustry.type.*;
import mindustry.ui.dialogs.CheckResearchView;
import mindustry.world.Tile;

/** Official save reader, planet presets, host research, objective and wire
 * behavior for both vanilla trees. No render loop or local game files. */
public final class CheckCampaign {
    /** Observe the pending one-second samples before SectorInfo.update clears them. */
    static final class Deltas {
        final SectorInfo info;
        final java.lang.reflect.Field net,raw;
        Deltas(Sector sector) throws ReflectiveOperationException {
            Vars.state.rules.sector=sector;
            info=sector.info=new SectorInfo();
            net=SectorInfo.class.getDeclaredField("coreDeltas");
            raw=SectorInfo.class.getDeclaredField("productionDeltas");
            net.setAccessible(true);
            raw.setAccessible(true);
        }
        int get(java.lang.reflect.Field field,Item item) throws IllegalAccessException {
            var counts=(int[])field.get(info);
            return counts==null?0:counts[item.id];
        }
        int core(Item item) throws IllegalAccessException {return get(net,item);}
        int produced(Item item) throws IllegalAccessException {return get(raw,item);}
        void compare(DataInputStream in,Item item,String context) throws IOException,IllegalAccessException {
            CheckLogicControl.equal(context+" net "+item.name,in.readInt(),core(item));
            CheckLogicControl.equal(context+" raw "+item.name,in.readInt(),produced(item));
        }
    }

    static String step;
    static int paid, payments, unlocks, scenarios, maps;
    static void eq(String key,Object rust,Object jar){
        if(!Objects.equals(rust,jar))throw new AssertionError(step+" "+key+" Rust="+rust+" JAR="+jar);
    }

    // Pathfinder stops a worker by interrupting it without waiting. A
    // second WorldLoadEvent can then replace the shared frontier while
    // the previous worker is still running. These traces have no ticks
    // between worlds. Finish the worker before resetting the next map.
    static void loadWorld() throws Exception {
        Events.fire(new WorldLoadEvent());
        stopPathfinder();
    }

    static void stopPathfinder() throws Exception {
        var slot=mindustry.ai.Pathfinder.class.getDeclaredField("thread");
        slot.setAccessible(true);
        var worker=(Thread)slot.get(Vars.pathfinder);
        if(worker!=null){
            worker.interrupt();
            worker.join(5000);
            if(worker.isAlive())throw new AssertionError("path worker still processing the previous sector");
        }
    }

    static void rules(DataInputStream input) throws Exception {
        Vars.waves=new Waves();
        for(var preset:Vars.content.sectors()){
            if(preset.sector==null || preset.sector.preset!=preset)continue;
            for(int i=0;i<3;i++){
                step=preset.name+" variant "+i;
                var save=new SaveReadState(Vars.world.makeSectorContext(preset.sector));
                if(i==2){
                    var path="/maps/"+input.readUTF()+".msav";
                    byte[] bytes;
                    try(var stream=CheckCampaign.class.getResourceAsStream(path)){
                        bytes=Objects.requireNonNull(stream,path).readAllBytes();
                    }
                    var crc=new java.util.zip.CRC32();
                    crc.update(bytes);
                    eq("map body",input.readInt(),(int)crc.getValue());
                    try(var stream=new DataInputStream(new java.util.zip.InflaterInputStream(new ByteArrayInputStream(bytes)))){
                        save.ruleString=SaveIO.getMeta(stream).tags.get("rules","{}");
                    }
                    maps++;
                }else save.ruleString=input.readUTF();
                SaveIO.getSaveWriter().readRules(save);
                Rules official=Vars.state.rules;
                preset.rules.get(official);
                loadWorld();
                official.cloudColor=preset.planet.landCloudColor;
                preset.planet.applyRules(official);
                var encoded=i==2?new String(input.readNBytes(input.readInt()),java.nio.charset.StandardCharsets.UTF_8):input.readUTF();
                var rust=JsonIO.read(Rules.class,encoded);
                // Compare the receiving side on both connections. Reading
                // a missing SpawnGroup.effect materializes StatusEffects.none.
                var received=JsonIO.read(Rules.class,JsonIO.write(official));
                // TeamRules.get initializes defaults lazily (including
                // derelict defaults). Force every slot on both builds.
                for(var team:Team.all){
                    received.teams.get(team);
                    rust.teams.get(team);
                }
                CheckLiveRules.match(step,received,rust);
                if(i==2){
                    var team=Team.get(19);
                    for(int block=339;block<=344;block++){
                        team.data().unitCap=Vars.content.block(block).unitCapModifier;
                        eq("cap "+block,input.readInt(),mindustry.entities.Units.getCap(team));
                    }
                    team.data().unitCap=0;
                }
                scenarios++;
            }
        }
    }

    static void packets(DataInputStream in) throws IOException {
        Vars.net=CheckRoundState.recipient;
        Vars.state.rules=new Rules();
        Vars.state.rules.sector=Planets.serpulo.sectors.get(170);
        for(var node:TechTree.all){
            step=in.readUTF();
            var bytes=ByteBuffer.wrap(in.readNBytes(in.readUnsignedShort()));
            var p=(ResearchedCallPacket)CheckRoundState.codec.read(bytes);
            eq("remaining",bytes.remaining(),0);
            p.handled();
            eq("tree order",step,node.content.name);
            eq("content",p.content,node.content);
            p.handleClient();
            if(!Vars.state.rules.researched.contains(node.content))throw new AssertionError(step);
        }
        eq("unique",367,Vars.state.rules.researched.size);
    }

    static Sector sector(String id){
        var parts=id.split("-");
        return Vars.content.planets().find(p->p.name.equals(parts[0])).sectors.get(Integer.parseInt(parts[1]));
    }

    static void research(DataInputStream input) throws Exception {
        var dialog=CheckResearchView.make();
        var ctl=CheckResearchView.controls();
        var saves=CheckResearchView.saves();
        Vars.state=new GameState();
        Vars.state.set(GameState.State.paused);
        Vars.indexer=new mindustry.ai.BlockIndexer();
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        for(var entry:TechTree.all)entry.content.clearUnlock();
        for(var planet:Vars.content.planets())for(var s:planet.sectors)s.save=null;
        Sector[] base=new Sector[5];
        int[] stock=new int[5];
        for(int i=0;i<base.length;i++){
            var sector=base[i]=sector(input.readUTF());
            sector.info=new SectorInfo();
            sector.save=saves.new SaveSlot(new arc.files.Fi("unused.msav"));
            stock[i]=input.readInt();
            sector.info.waves=input.readBoolean();
            sector.info.hasCore=true;
            sector.info.storageCapacity=500;
        }
        Items.copper.unlock();
        Item item=Vars.content.item(input.readShort());
        var r=Vars.state.rules;
        r.sector=base[0];
        r.planet=base[0].planet;
        r.waves=true;
        var pos=Vars.world.tile(12,12);
        pos.setBlock(r.planet.defaultCore,r.defaultTeam,0);
        pos.build.onProximityUpdate();
        r.defaultTeam.items().set(item,stock[0]);
        for(int i=1;i<base.length;i++)base[i].info.items.set(item,stock[i]);
        item.unlock();
        ctl.checkAutoUnlocks();
        for(int action=0;action<4;action++){
            step=input.readUTF();
            var project=TechTree.all.find(n->n.content.name.equals(step));
            if(action==2){
                r.defaultTeam.items().set(item,200);
                project.setupRequirements(project.requirements);
            }
            if(!project.parent.content.unlocked() || project.objectives.contains(o->!o.complete()))
                throw new AssertionError("premature purchase "+step);
            var before=project.finishedRequirements[0].amount;
            boolean reversed=dialog.pay(project,base[1],base[2]);
            ctl.checkAutoUnlocks();
            int contributed=project.finishedRequirements[0].amount;
            eq("completion",input.readBoolean(),project.content.unlocked());
            eq("spent",input.readInt(),contributed-before);
            eq("saved",input.readInt(),project.content.unlocked()?0:contributed);
            eq("objective",new MapObjectives.ResearchObjective(project.content).update(),project.content.unlocked());
            for(boolean reverse:new boolean[]{false,true}){
                for(var sector:base){
                    int expected=input.readInt();
                    if(reverse==reversed)eq("base "+sector,expected,sector.items().get(item));
                }
            }
            paid+=contributed-before;
            payments++;
            if(project.content.unlocked())unlocks++;
        }
        step=input.readUTF();
        var next=TechTree.all.find(n->n.content.name.equals(step)).content;
        eq("before capture",input.readBoolean(),next.unlocked());
        r.waves=false;
        ctl.checkAutoUnlocks();
        eq("after capture",input.readBoolean(),next.unlocked());
    }

    static void discoveries(Path dir) throws IOException {
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("discoveries.bin"))))){
            for(int sample=0;sample<4;sample++){
                Vars.state=new GameState();
                Vars.indexer=new mindustry.ai.BlockIndexer();
                for(int y=0;y<40;y++)for(int x=0;x<40;x++)Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
                var team=Team.get(in.readUnsignedByte());
                var rules=Vars.state.rules;
                rules.defaultTeam=Team.get(in.readUnsignedByte());
                if(in.readBoolean())rules.sector=Planets.serpulo.sectors.get(170);
                Items.graphite.clearUnlock();
                Liquids.oil.clearUnlock();
                // Client hints cannot grant these on the host.
                rules.researched.add(Items.graphite);
                rules.researched.add(Liquids.oil);
                var made=new MapObjectives.ResearchObjective(Items.graphite);
                var pumped=new MapObjectives.ProduceObjective(Liquids.oil);
                var source=Vars.world.tile(16,16);
                source.setBlock(Blocks.graphitePress,team,0);
                var tank=Vars.world.tile(24,24);
                tank.setBlock(Blocks.liquidRouter,team,0);
                source.build.items.set(Items.coal,8);
                tank.build.liquids.add(Liquids.oil,0.0001f);
                var first=new java.util.ArrayList<mindustry.ctype.Content>();
                for(int tick=1;tick<=480;tick++){
                    step="discovery scenario="+sample+" tick="+tick;
                    arc.util.Time.delta=1;
                    arc.util.Time.time++;
                    arc.util.Time.setInternalTime(arc.util.Time.time);
                    if(tick==101){
                        tank.build.liquids.clear();
                        tank.build.liquids.add(Liquids.oil,1);
                    }
                    source.build.update();
                    tank.build.update();
                    eq("graphite",in.readBoolean(),made.update());
                    eq("oil",in.readBoolean(),pumped.update());
                    if(made.update()&&!first.contains(Items.graphite))first.add(Items.graphite);
                    if(pumped.update()&&!first.contains(Liquids.oil))first.add(Liquids.oil);
                    if(tick%120==0){
                        var data=new ByteArrayOutputStream();
                        source.build.writeSync(new arc.util.io.Writes(new DataOutputStream(data)));
                        byte[] bytes=in.readNBytes(in.readUnsignedShort());
                        if(!java.util.Arrays.equals(bytes,data.toByteArray()))throw new AssertionError(step+" block mismatch");
                        var snapshot=new DataInputStream(new ByteArrayInputStream(bytes));
                        source.build.readSync(new arc.util.io.Reads(snapshot),source.build.version());
                        eq("block trailing",snapshot.read(),-1);
                    }
                }
                eq("packets",in.readUnsignedByte(),first.size());
                for(var kind:first){
                    var buffer=ByteBuffer.wrap(in.readNBytes(in.readUnsignedShort()));
                    var p=(ResearchedCallPacket)CheckRoundState.codec.read(buffer);
                    p.handled();
                    eq("typed discovery",p.content,kind);
                    eq("trailing",buffer.remaining(),0);
                }
            }
            eq("discovery trace trailing",in.read(),-1);
        }
    }

    static int settings(Path dir) throws Exception {
        int checked=0;
        Vars.net=CheckRoundState.recipient;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("campaign-settings.bin"))))){
            for(;checked<640;checked++){
                var options=new CampaignRules();
                options.difficulty=Difficulty.all[in.readUnsignedByte()];
                int flags=in.readUnsignedByte();
                options.fog=(flags&1)!=0;
                options.hideSpawns=(flags&2)!=0;
                options.randomWaveAI=(flags&4)!=0;
                options.pauseDisabled=(flags&8)!=0;
                options.rtsAI=(flags&16)!=0;
                var r=JsonIO.read(Rules.class,in.readUTF());
                step=r.planet+" settings "+checked;
                var team=r.teams.get(r.waveTeam);
                boolean previous=team.rtsAi;
                options.apply(r.planet,r);
                eq("controller changed",in.readBoolean(),previous!=team.rtsAi);
                var stream=ByteBuffer.wrap(in.readNBytes(in.readUnsignedShort()));
                var packet=(mindustry.gen.SetRulesCallPacket)CheckRoundState.codec.read(stream);
                packet.handled();
                eq("remaining",stream.remaining(),0);
                CheckLiveRules.match(step,r,packet.rules);
            }
            if(in.read()!=-1)throw new AssertionError("extra planet settings");
        }
        return checked;
    }

    public static void main(String[] args)throws Exception{
        Path dir=Path.of(args[0]);
        CheckRoundState.init(dir);
        try(var input=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("campaign.bin"))))){
            eq("technology table",input.readUTF(),InspectCampaign.research());
            rules(input);
            packets(input);
            research(input);
            research(input);
            eq("trailing bytes",input.read(),-1);
        }
        discoveries(dir);
        System.out.println("OK campaign build="+Version.buildString()+" presets="+scenarios+" maps="+maps+" caps="+(maps*6)+" packets="+TechTree.all.size
            +" payments="+payments+" items="+paid+" completions="+unlocks+" production=1920 syncs=16 options="+settings(dir));
    }
}
