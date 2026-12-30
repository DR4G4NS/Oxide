import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.BlockIndexer;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.blocks.logic.LogicBlock.LogicBuild;
import mindustry.world.blocks.payloads.UnitPayload;
import mindustry.world.blocks.payloads.PayloadConveyor.PayloadConveyorBuild;
import mindustry.world.blocks.units.UnitBlock.UnitBuild;
import mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild;

/** Follow every vanilla plan and upgrade both before and after a processor. */
public final class CheckUnitProduction {
    static final Map<String,Integer> errors=new LinkedHashMap<>();
    static int trial,tick,block,steps,working,output,wet,saves;
    static void check(String name,float rust,float actual) {
        if (Float.compare(rust,actual)!=0 && errors.merge(name,1,Integer::sum)<=3)
            System.err.println("case="+trial+" block="+block+" tick="+tick+" "+name+" Rust="+rust+" JAR="+actual);
    }

    static UnitBuild restore(UnitBuild source,byte[] bytes) throws IOException {
        var in=new DataInputStream(new ByteArrayInputStream(bytes));
        byte revision=in.readByte();
        if(revision!=source.version()) throw new AssertionError("revision "+source.block);
        var restored=(UnitBuild)source.block.newBuilding().create(source.block,source.team);
        restored.tile=source.tile;
        restored.readAll(arc.util.io.Reads.get(in),revision);
        if (in.read()!=-1) throw new AssertionError("trailing "+source.block);
        return restored;
    }

    static void checkpoint(UnitBuild maker,int id,DataInputStream in) throws IOException {
        var rust=restore(maker,in.readNBytes(in.readInt()));
        var bytes=new ByteArrayOutputStream();
        bytes.write(maker.version());
        maker.writeAll(arc.util.io.Writes.get(new DataOutputStream(bytes)));
        var official=restore(maker,bytes.toByteArray());
        check("efficiency",rust.efficiency,official.efficiency);
        check("optional",rust.optionalEfficiency,official.optionalEfficiency);
        check("native energy",rust.power.status,official.power.status);
        check("native progress",rust.progress,official.progress);
        check("native payload",rust.payload==null?-1:rust.payload.unit.type.id,
              official.payload==null?-1:official.payload.unit.type.id);
        check("outbound x",rust.payVector.x,official.payVector.x);
        check("outbound y",rust.payVector.y,official.payVector.y);
        if (id>=0) check("native liquid",rust.liquids.get(Vars.content.liquid(id)),
            official.liquids.get(Vars.content.liquid(id)));
        for(var item:Vars.content.items())
            check(item.name,rust.items.get(item),official.items.get(item));
        check("before read",in.readFloat(),official.efficiency);
        official.update();
        check("resume efficiency",in.readFloat(),official.efficiency);
        check("resume progress",in.readFloat(),official.progress);
        check("resume liquid",in.readFloat(),id<0?0f:official.liquids.get(Vars.content.liquid(id)));
        check("resume inventory",in.readInt(),official.items.total());
        saves++;
    }

    static void replay(String code,DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Vars.state=new GameState();
        Vars.indexer=new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        block=in.readShort();
        int plan=in.readShort(), input=in.readShort();
        boolean first=in.readBoolean();
        for(int i=0;i<2;i++){
            boolean observer=(i==0)==first;
            int xy=observer?24:14;
            var tile=Vars.world.tile(xy,xy);
            tile.setBlock(Vars.content.block(observer?443:block),Team.sharded,0);
            tile.build.placed();
        }
        Vars.world.setGenerating(false);
        var maker=(UnitBuild)Vars.world.build(14,14);
        var logic=(LogicBuild)Vars.world.build(24,24);
        maker.updateProximity();
        logic.updateProximity();
        logic.updateCode(code);
        if (logic.executor.instructions.length!=8) throw new AssertionError("processor");
        if (maker instanceof UnitFactoryBuild factory) factory.currentPlan=plan;
        else maker.payload=new UnitPayload(Vars.content.unit(input).create(Team.sharded));
        maker.progress=in.readFloat();
        int id=in.readShort();
        float supply=in.readFloat();
        if (id>=0) maker.liquids.add(Vars.content.liquid(id),supply);
        for(int c=in.readInt();c>0;c--)
            maker.items.add(Vars.content.item(in.readShort()),in.readInt());
        Time.setInternalTime(0);
        for(tick=0;tick<16;tick++){
            Time.delta=in.readFloat();
            Time.update();
            Vars.state.updateId++;
            maker.power.status=in.readFloat();
            maker.enabled=in.readBoolean();
            Groups.build.update();
            for(var key:new String[]{"fraction","used","held","stock","total","fluid"})
                check(key,in.readFloat(),(float)logic.executor.optionalVar(key).num());
            if (logic.executor.optionalVar("used").num()>0) working++;
            check("progress",in.readFloat(),maker.progress);
            float left=id<0?0f:maker.liquids.get(Vars.content.liquid(id));
            check("liquid",in.readFloat(),left);
            if (left>0) wet++;
            check("inventory",in.readInt(),maker.items.total());
            int type=maker.payload==null?-1:maker.payload.unit.type.id;
            check("payload",in.readShort(),type);
            check("admission",in.readBoolean()?1:0,maker.shouldConsumePower?1:0);
            check("power request",in.readBoolean()?1:0,maker.block.consPower.requestedPower(maker)>0f?1:0);
            if (type!=input) output++;
            if (in.readBoolean()) checkpoint(maker,id,in);
            steps++;
        }
    }

    static void queued(DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Time.setInternalTime(0);
        Vars.state = new GameState();
        Vars.state.rules.unitCap = 8;
        Vars.state.rules.unitFactoryActivationDelay = 100f;
        Team.sharded.rules().unitFactoryActivationDelay = 50f;
        Vars.indexer = new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        block = in.readShort();
        int input = in.readShort();
        boolean loaded = in.readBoolean();
        UnitBuild maker = null;
        PayloadConveyorBuild lane = null;
        for (int n=0;n<2;n++) {
            var tile = Vars.world.tile(in.readInt());
            tile.setBlock(Vars.content.block(in.readShort()),Team.sharded,in.readUnsignedByte());
            tile.build.placed();
            if (tile.build instanceof UnitBuild b) maker = b;
            else lane = (PayloadConveyorBuild)tile.build;
        }
        Vars.world.setGenerating(false);
        maker.updateProximity();
        lane.updateProximity();
        if (lane.next != maker) throw new AssertionError("misaligned receiver");
        if (loaded) lane.item = new UnitPayload(Vars.content.unit(10).create(Team.sharded));
        if (maker instanceof UnitFactoryBuild factory) factory.currentPlan = 0;
        else maker.payload = new UnitPayload(Vars.content.unit(input).create(Team.sharded));
        maker.progress = in.readFloat();
        int liquid = in.readShort();
        float amount = in.readFloat();
        if (liquid>=0) maker.liquids.add(Vars.content.liquid(liquid),amount);
        for (int count=in.readInt();count>0;count--)
            maker.items.add(Vars.content.item(in.readShort()),in.readInt());

        for (int sample=0; sample<6; sample++) {
            Vars.state.tick = in.readDouble();
            Time.setInternalTime(in.readFloat());
            if (in.readBoolean() != Team.sharded.activateUnitFactories() ||
                    in.readBoolean() != maker.shouldConsume())
                throw new AssertionError("activation "+block+" tick "+Vars.state.tick+" interval "+Time.time);
        }
        for (tick=1;tick<=420;tick++) {
            Vars.state.tick += 1.;
            Time.delta = 1f;
            Time.update();
            Vars.state.updateId++;
            maker.power.status = in.readFloat();
            Groups.build.update();
            check("queued progress",in.readFloat(),maker.progress);
            check("queued input",in.readFloat(),liquid<0 ? 0f : maker.liquids.get(Vars.content.liquid(liquid)));
            check("queued efficiency",in.readFloat(),maker.efficiency);
            check("queued stock",in.readInt(),maker.items.total());
            int kind = in.readShort();
            check("queued cargo",kind,maker.payload == null ? -1 : maker.payload.unit.type.id);
            if (kind>=0) {
                check("queued x",in.readFloat(),maker.payVector.x);
                check("queued y",in.readFloat(),maker.payVector.y);
            }
            check("waiting conveyor",in.readBoolean() ? 1 : 0,lane.item == null ? 0 : 1);
        }
    }

    static void handoff(DataInputStream in) throws Exception {
        Groups.clear();
        Time.clear();
        Time.setInternalTime(0);
        Vars.state = new GameState();
        Vars.state.rules.unitCap = 20;
        Vars.indexer = new BlockIndexer();
        Vars.world.setGenerating(true);
        Vars.world.resize(32,32).fill();
        block = in.readShort();
        int kind = in.readShort(), output = in.readInt();
        var tile = Vars.world.tile(14,14);
        tile.setBlock(Vars.content.block(block), Team.sharded, 0);
        var maker = (UnitBuild)tile.build;
        maker.placed();
        if (output >= 0) {
            Vars.world.tile(output).setBlock(mindustry.content.Blocks.payloadVoid, Team.sharded, 0);
            Vars.world.tile(output).build.placed();
        }
        Vars.world.setGenerating(false);
        maker.updateProximity();
        if (output >= 0) Vars.world.tile(output).build.updateProximity();

        float start = in.readFloat();
        int liquid = in.readShort();
        float supply = in.readFloat();
        if (liquid >= 0) maker.liquids.add(Vars.content.liquid(liquid), supply);
        for (int n = in.readInt(); n > 0; n--)
            maker.items.add(Vars.content.item(in.readShort()), in.readInt());
        for (tick = 1; tick <= 420; tick++) {
            if (tick == 1 || tick == 181) {
                if (maker.payload != null) throw new AssertionError("blocked output " + block);
                var unit = Vars.content.unit(kind).create(Team.sharded);
                unit.set(maker.x, maker.y);
                unit.rotation = 0f;
                maker.handlePayload(maker, new UnitPayload(unit));
                if (tick == 1) maker.progress = start;
            }
            float dt = in.readFloat();
            Time.setDeltaProvider(() -> dt);
            Time.delta = dt;
            Time.update();
            Vars.state.tick += dt;
            Vars.state.updateId++;
            maker.power.status = 1f;
            maker.update();
            check("handoff progress", in.readFloat(), maker.progress);
            int held = maker.payload == null ? -1 : maker.payload.unit.type.id;
            check("handoff passenger", in.readShort(), held);
            if (tick == 180 && output >= 0) {
                var sink = (mindustry.world.blocks.payloads.PayloadVoid.PayloadVoidBuild)Vars.world.tile(output).build;
                if (sink.getPayload() == null) throw new AssertionError("missing transfer " + block);
                check("transfer x", in.readFloat(), sink.payVector.x);
                check("transfer y", in.readFloat(), sink.payVector.y);
            }
            if (tick == 1 || tick == 180 || tick == 181 || tick == 360 || tick == 420) {
                var frame = new DataInputStream(new ByteArrayInputStream(in.readNBytes(in.readInt())));
                var receiver = (UnitBuild)maker.block.newBuilding().create(maker.block, maker.team);
                receiver.tile = tile;
                receiver.readSync(arc.util.io.Reads.get(frame), maker.version());
                if (frame.read() != -1) throw new AssertionError("trailing handoff data " + block);
                check("handoff sync", receiver.progress, maker.progress);
                check("handoff payload sync", receiver.payload == null ? -1 : receiver.payload.unit.type.id, held);
                handoffFrames++;
            }
        }
    }

    static int handoffFrames;

    public static void main(String[] args) throws Exception {
        Version.init();
        CheckTerrain.init();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        Vars.player=Player.create();
        Vars.pathfinder=new mindustry.ai.Pathfinder();
        Vars.controlPath=new mindustry.ai.ControlPathfinder();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"unit-production.bin"))))) {
            String code=in.readUTF();
            int cases=in.readInt();
            for(trial=0;trial<cases;trial++) replay(code,in);
            if(in.read()!=-1) throw new AssertionError("trailing unit production");
        }
        int layouts = trial;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"queued-unit.bin"))))) {
            for(trial=0;trial<32;trial++) queued(in);
            if(in.read()!=-1) throw new AssertionError("trailing queued production");
        }
        int queues = trial;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"upgrade-handoff.bin"))))) {
            for(trial=0;trial<16;trial++) handoff(in);
            if(in.read()!=-1) throw new AssertionError("trailing upgrade handoffs");
        }
        if (!errors.isEmpty()) throw new AssertionError(errors);
        System.out.println("OK unit production build="+Version.buildString()+" layouts="+layouts+" steps="+steps+
            " working="+working+" output="+output+" wet="+wet+" saves="+saves+" queued="+queues+" queuedTicks="+(420*queues)+" activation="+(6*queues)+
            " handoffs="+trial+" handoffTicks="+(420*trial)+" handoffFrames="+handoffFrames);
    }
}
