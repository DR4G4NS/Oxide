import arc.Core;
import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.*;
import mindustry.content.*;
import mindustry.core.*;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.net.Net;
import mindustry.world.blocks.ConstructBlock;
import mindustry.world.blocks.ConstructBlock.ConstructBuild;
import mindustry.world.blocks.storage.CoreBlock.CoreBuild;

/** Compare a survival Alpha's construction, reversal and remote beam to the official client. */
public final class CheckPartialBuild {
    static DataInputStream snapshot(Path path, int count) throws IOException {
        var in = new DataInputStream(new ByteArrayInputStream(Files.readAllBytes(path)));
        if (in.readShort() != count || in.readShort() != in.available())
            throw new AssertionError("snapshot envelope " + path);
        return in;
    }

    static void verifyBeam(Path path, int pos) throws IOException {
        var in = snapshot(path, 2);
        Unit alpha = UnitTypes.alpha.create(Team.sharded);
        if (in.readInt() != 2 || in.readUnsignedByte() != alpha.classId())
            throw new AssertionError("builder identity");
        alpha.readSync(Reads.get(in));
        if (alpha.plans.size != 1 || !alpha.plans.first().breaking || alpha.plans.first().tile().pos() != pos)
            throw new AssertionError("observer did not receive the breaking beam");
        var player = Player.create();
        if (in.readInt() != 1 || in.readUnsignedByte() != player.classId())
            throw new AssertionError("player identity");
        player.readSync(Reads.get(in));
        if (in.available() != 0) throw new AssertionError("unread entity bytes " + in.available());
    }

    static void inventory(CoreBuild core, int metaglass, int plastanium) {
        if (core.items.get(Items.metaglass) != metaglass || core.items.get(Items.plastanium) != plastanium)
            throw new AssertionError("unexpected core inventory " + core.items);
    }

    public static void main(String[] args) throws Exception {
        Vars.headless = true;
        Core.settings = new arc.Settings();
        Vars.content = new ContentLoader();
        Vars.content.createBaseContent();
        Vars.content.init();
        Vars.state = new GameState();
        Vars.net = new Net(null);
        Groups.init();
        Vars.world = new World();
        Vars.world.resize(140, 140).fill();
        Vars.indexer = new BlockIndexer();
        Vars.controlPath = new ControlPathfinder();
        Vars.pathfinder = new Pathfinder();
        Time.delta = 1f;
        Path dir = Path.of(args[0]);
        var origin = Vars.world.tile(44, 104);
        var wall = Blocks.plastaniumWallLarge;
        var builder = UnitTypes.alpha.create(Team.sharded);
        var coreTile = Vars.world.tile(50, 100);
        coreTile.setBlock(Blocks.coreShard, Team.sharded, 0);
        var core = (CoreBuild)coreTile.build;
        core.storageCapacity = 4000;
        core.items.set(Items.metaglass, 100);
        core.items.set(Items.plastanium, 100);
        origin.setBlock(ConstructBlock.get(wall.size), Team.sharded, 0);
        var build = (ConstructBuild)origin.build;
        build.setConstruct(Blocks.air, wall);
        float speed = builder.type.buildSpeed / build.buildCost;
        for (int tick = 1; tick <= 240; tick++) build.construct(builder, core, speed, null);
        inventory(core, 96, 90);
        for (int tick = 241; tick <= 480; tick++) {
            build.deconstruct(builder, core, speed);
            if (tick == 360) {
                verifyBeam(dir.resolve("partial-entity-360.bin"), origin.pos());
                var in = snapshot(dir.resolve("partial-360.bin"), 1);
                if (in.readInt() != origin.pos() || in.readShort() != build.block.id)
                    throw new AssertionError("ConstructBuild identity");
                float before = build.progress;
                build.readSync(Reads.get(in), build.version());
                if (in.available() != 0 || build.current != wall || build.previous != Blocks.air
                    || before != build.progress)
                    throw new AssertionError("ConstructBuild progress " + before + " / " + build.progress);
            }
        }
        inventory(core, 98, 95);
        try(var last=new DataInputStream(Files.newInputStream(dir.resolve("partial-480.bin")))){
            if(origin.build!=build || build.progress!=last.readFloat() || build.progress<=0 || last.read()!=-1)
                throw new AssertionError("reverse build at 480 "+build.progress);
        }
        build.deconstruct(builder, core, speed);
        if(origin.block()!=Blocks.air || build.progress!=0)throw new AssertionError("reverse build at 481");
        inventory(core, 98, 95);
        Vars.state.rules.sector=Planets.serpulo.sectors.get(170);
        try(var balances=new DataInputStream(Files.newInputStream(dir.resolve("campaign-refunds.bin")))){
            for(int mask=0;mask<5;mask++){
                Items.plastanium.clearUnlock();
                Items.metaglass.clearUnlock();
                core.items.set(Items.metaglass,100);
                core.items.set(Items.plastanium,100);
                origin.setBlock(ConstructBlock.get(wall.size),Team.sharded,0);
                var site=(ConstructBuild)origin.build;
                site.setConstruct(Blocks.air,wall);
                for(int tick=1;tick<=240;tick++)site.construct(builder,core,speed,null);
                core.items.clear();
                if((mask&1)!=0)Items.metaglass.quietUnlock();
                if((mask&2)!=0)Items.plastanium.quietUnlock();
                for(int tick=241;tick<=481;tick++){
                    if(mask==4 && tick==361)Items.plastanium.quietUnlock();
                    site.deconstruct(builder,core,speed);
                    inventory(core,balances.readInt(),balances.readInt());
                    if(tick==360){
                        var in=snapshot(dir.resolve("refund-"+mask+".bin"),1);
                        if(in.readInt()!=origin.pos() || in.readShort()!=site.block.id)throw new AssertionError("campaign site");
                        float at=site.progress;
                        site.readSync(Reads.get(in),site.version());
                        if(site.progress!=at || in.read()!=-1)throw new AssertionError("campaign progress "+mask);
                    }
                }
                if(origin.block()!=Blocks.air)throw new AssertionError("site not removed");
            }
            if(balances.read()!=-1)throw new AssertionError("unread balances");
        }
        System.out.println("OK partial build ticks=481 remote break and resources campaign=5 refundSamples=1205");
    }
}
