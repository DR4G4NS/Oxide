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

    static int samples, mismatches;
    static void compareCells(DataInputStream in,int[] cells,int scenario,String stage) throws IOException {
        for(int pos:cells){
            var tile=Vars.world.tile(pos);
            int id=in.readShort(), origin=in.readInt(), stream=in.readShort();
            int jar=tile.block().id, linked=tile.build==null?-1:tile.build.pos();
            boolean solid=in.readBoolean(), blocked=in.readBoolean(), ore=in.readBoolean();
            boolean available=tile.block()==Blocks.air && tile.drop()==Items.copper;
            int packed=Vars.pathfinder.packTile(tile);
            boolean impassable=Pathfinder.costTypes.get(Pathfinder.costGround).getCost(Team.sharded.id,packed)<0;
            if(id!=jar || origin!=linked || stream!=jar || solid!=tile.solid() || blocked!=impassable || ore!=available){
                if(++mismatches<=10) System.err.printf(
                    "scenario=%d %s at %d,%d live=%d link=%d join=%d solid=%b blocked=%b ore=%b JAR=%d link=%d solid=%b blocked=%b ore=%b%n",
                    scenario,stage,tile.x,tile.y,id,origin,stream,solid,blocked,ore,jar,linked,tile.solid(),impassable,available);
            }
            samples++;
        }
    }

    /** Compare linked cells against the live game as the server restarts between placements. */
    static void vacancies(Path dir,Unit builder) throws IOException {
        Vars.state.rules.sector=null;
        Vars.world.beginMapLoad();
        Core.app=new arc.mock.MockApplication();
        Core.audio=new arc.mock.MockAudio();
        Vars.fogControl=new mindustry.game.FogControl();
        Vars.player=Player.create();
        int n=0;
        try(var in=new DataInputStream(Files.newInputStream(dir.resolve("vacated-footprint.bin")))){
            while(in.available()>0){
                var old=Vars.content.block(in.readShort());
                boolean instant=in.readBoolean();
                int[] order={in.readInt(),in.readInt()};
                int[] cells=new int[in.readInt()];
                for(int i=0;i<cells.length;i++) cells[i]=in.readInt();
                var center=Vars.world.tile(44,104);
                int edge=Math.max(order[0],order[1]);
                for(int pos:cells) Vars.world.tile(pos).setOverlayQuiet(pos==edge?Blocks.oreCopper:Blocks.air);
                center.setBlock(old,Team.sharded,0);
                compareCells(in,cells,n,"initial");
                center.build.damage(center.build.health+1);
                compareCells(in,cells,n,"destroyed");
                for(int pos:order){
                    var tile=Vars.world.tile(pos);
                    if(!instant){
                        tile.setBlock(ConstructBlock.get(1),Team.sharded,0);
                        ((ConstructBuild)tile.build).setConstruct(Blocks.air,Blocks.copperWall);
                        compareCells(in,cells,n,"site");
                    }
                    ConstructBlock.constructFinish(tile,Blocks.copperWall,builder,(byte)0,Team.sharded,null);
                    if(instant) compareCells(in,cells,n,"instant");
                    compareCells(in,cells,n,"completed");
                    compareCells(in,cells,n,"restored");
                }
                for(int pos:order){
                    ConstructBlock.deconstructFinish(Vars.world.tile(pos),Blocks.copperWall,builder);
                    compareCells(in,cells,n,"removed");
                }
                compareCells(in,cells,n,"restored empty");
                n++;
            }
        }
        if(mismatches!=0 || n!=12 || samples!=1276)
            throw new AssertionError("vacated cells scenarios="+n+" samples="+samples+" mismatches="+mismatches);
        System.out.println("Vacated cells scenarios="+n+" samples="+samples);
    }

    static void siteMovement(Path dir) throws IOException {
        Vars.collisions=new mindustry.entities.EntityCollisions();
        for(var tile:Vars.world.tiles) tile.setFloor(Blocks.stone.asFloor());
        var center=Vars.world.tile(44,104);
        int sites=0, solid=0, moves=0, errors=0;
        var kinds=new java.util.HashSet<Short>();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("construction-solidity.bin"))))){
            while(in.available()>0){
                var next=Vars.content.block(in.readShort());
                var previous=Vars.content.block(in.readShort());
                kinds.add(next.id);
                center.setAir();
                center.setBlock(ConstructBlock.get(next.size),Team.sharded,0);
                var site=(ConstructBuild)center.build;
                site.setConstruct(previous,next);
                if(in.readBoolean()!=center.solid()) throw new AssertionError("solid "+previous.name+" -> "+next.name);
                if(center.solid()) ++solid;
                ++sites;
                for(int side=0;side<6;side++){
                    var u=Vars.content.unit(in.readShort()).create(Team.sharded);
                    u.elevation=in.readFloat();
                    u.set(in.readFloat(),center.worldy());
                    float x=in.readFloat(),y=in.readFloat();
                    u.move(40,0);
                    if((u.x!=x || u.y!=y) && ++errors<=6)
                        System.err.println(previous.name+" -> "+next.name+" "+u.type+" JAR="+u.x+","+u.y+" Rust="+x+","+y);
                    ++moves;
                }
            }
        }
        if(errors!=0 || kinds.size()!=266 || sites!=658 || solid!=569 || moves!=3948) throw new AssertionError("sites="+sites+" errors="+errors);
        System.out.println("Site contacts buildings="+kinds.size()+" sites="+sites+" solid="+solid+" moves="+moves);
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
        CheckSiteLedger.compare(dir,builder,core);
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
        vacancies(dir,builder);
        siteMovement(dir);
        CheckSiteSensors.compare(dir,builder);
        CheckSiteVersions.compare(dir);
        System.out.println("OK partial build ticks=481 remote break and resources campaign=5 refundSamples=1205");
    }
}
