import arc.math.geom.QuadTree;
import arc.math.geom.Rect;
import arc.util.Time;
import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.content.Liquids;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.world.blocks.power.PowerGraph;

/** Real graph evolution under intermittent supply, a live projector and
 * two batteries of different capacities. Compare levels and wire floats. */
public final class CheckGrid {
    static int cases,ticks,active,partial,unpowered,snapshots;
    static int sensors;
    static final mindustry.logic.LAccess[] fields={
        mindustry.logic.LAccess.powerNetIn, mindustry.logic.LAccess.powerNetOut,
        mindustry.logic.LAccess.powerNetStored, mindustry.logic.LAccess.powerNetCapacity,
        mindustry.logic.LAccess.totalPower
    };

    static void sensor(DataInputStream in,Building b)throws IOException{
        for(var field:fields){
            float rust=in.readFloat(), actual=(float)b.sense(field);
            if(rust!=actual)CheckForce.mismatch("meter "+b.block+" "+field,Float.toString(rust),Float.toString(actual));
            sensors++;
        }
    }

    static Building place(int x,int id){
        var tile=Vars.world.tile(x,20);
        tile.setBlock(Vars.content.block(id),Team.sharded,0);
        return tile.build;
    }
    static void body(DataInputStream in,Building b)throws Exception{
        byte[] expected=in.readNBytes(in.readUnsignedShort());
        var bytes=new ByteArrayOutputStream();
        b.writeSync(new Writes(new DataOutputStream(bytes)));
        if(!Arrays.equals(bytes.toByteArray(),expected)){
            var hex=HexFormat.of();
            CheckForce.mismatch("sync "+b.block.id,hex.formatHex(expected),hex.formatHex(bytes.toByteArray()));
        }
        var body=new DataInputStream(new ByteArrayInputStream(expected));
        b.readSync(new Reads(body),b.version());
        if(body.available()!=0)throw new AssertionError("unread battery body");
        snapshots++;
    }
    static void run(DataInputStream in)throws Exception{
        Groups.clear();
        Vars.world.resize(40,40).fill();
        Time.time=0;
        Time.setInternalTime(0);
        CheckForce.seen.clear();
        var panel=place(17,313);
        var small=place(18,306);
        var large=place(19,307);
        var tower=place(22,253);
        var target=place(26,216);
        var data=Team.sharded.data();
        data.buildingTree=new QuadTree<>(new Rect(0,0,Vars.world.unitWidth(),Vars.world.unitHeight()));
        var graph=new PowerGraph(true);
        for(var b:new Building[]{panel,small,large,tower}){
            data.buildingTree.insert(b);
            graph.add(b);
        }
        data.buildingTree.insert(target);
        small.power.status=in.readFloat();
        large.power.status=in.readFloat();
        tower.power.status=0;
        for(int tick=1;tick<=960;tick++){
            CheckForce.label="grid="+cases+" tick="+tick;
            Time.delta=in.readFloat();
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            Vars.state.updateId++;
            panel.enabled=in.readBoolean();
            target.health=in.readBoolean()?10f:target.maxHealth;
            tower.liquids.set(Liquids.hydrogen,in.readBoolean()?4f:0f);
            if(in.readBoolean())tower.applyBoost(1.75f,4f);
            tower.enabled=in.readBoolean();
            small.enabled=in.readBoolean();
            large.enabled=in.readBoolean();
            panel.update();
            small.update();
            large.update();
            tower.update();
            float demand=graph.getPowerNeeded();
            CheckForce.same("demand",in.readFloat(),demand);
            graph.update();
            CheckForce.same("supply",in.readFloat(),tower.power.status);
            CheckForce.same("target",in.readFloat(),target.health);
            if(demand>0)active++;
            if(tower.power.status>0&&tower.power.status<1)partial++;
            if(tower.power.status==0)unpowered++;
            for(var b:new Building[]{panel,small,large,tower})sensor(in,b);
            for(var b:new Building[]{small,large}){
                CheckForce.same("level "+b.block.id,in.readFloat(),b.power.status);
                CheckForce.same("energy "+b.block.id,in.readFloat(),b.power.status*b.block.consPower.capacity);
                if(tick%120==0)body(in,b);
            }
            ticks++;
        }
        cases++;
    }

    static int diodeTicks,changes;
    static void diodes(DataInputStream in,int which)throws Exception{
        Groups.clear();
        Vars.world.resize(40,40).fill();
        CheckForce.seen.clear();
        Time.delta=1f;
        var batteries=new Building[6];
        for(int i=0;i<3;i++){
            var graph=new PowerGraph(true);
            graph.add(batteries[2*i]=place(5+i*4,306));
            graph.add(batteries[2*i+1]=place(6+i*4,307));
        }
        boolean reverse=in.readBoolean();
        var diodes=new Building[]{place(8,305),place(12,305)};
        var before=new float[6];
        for(int tick=1;tick<=480;tick++){
            CheckForce.label="diodes="+which+" tick="+tick;
            Time.time+=Time.delta;
            Time.setInternalTime(Time.time);
            Vars.state.updateId++;
            for(int i=0;i<batteries.length;i++){
                var b=batteries[i];
                b.enabled=in.readBoolean();
                float injected=in.readFloat();
                if(injected>=0)b.power.status=injected;
                before[i]=b.power.status;
                b.update();
            }
            for(var d:diodes){
                d.rotation=in.readUnsignedByte();
                d.enabled=in.readBoolean();
            }
            for(int i=0;i<6;i+=2)batteries[i].power.graph.update();
            diodes[reverse?1:0].update();
            diodes[reverse?0:1].update();
            for(int i=0;i<batteries.length;i++){
                var b=batteries[i];
                if(before[i]!=b.power.status)changes++;
                CheckForce.same("level "+i,in.readFloat(),b.power.status);
                CheckForce.same("energy "+i,in.readFloat(),b.power.status*b.block.consPower.capacity);
                sensor(in,b);
                if(tick%120==0)body(in,b);
            }
            diodeTicks++;
        }
    }

    static int members, balances;

    static void mergedGrid(DataInputStream in) throws Exception {
        Groups.clear();
        Vars.world.setGenerating(true);
        Vars.world.resize(40, 40).fill();
        int count = in.readInt();
        for (int i = 0; i < count; i++) {
            var tile = Vars.world.tile(in.readInt());
            tile.setBlock(Vars.content.block(in.readShort()), Team.sharded, 0);
            tile.build.enabled = in.readBoolean();
            int links = in.readInt();
            for (int j = 0; j < links; j++) tile.build.power.links.add(in.readInt());
        }
        for (var tile : Vars.world.tiles) if (tile.build != null) tile.build.updateProximity();
        Vars.world.setGenerating(false);
        int start = in.readInt();
        var graph = Vars.world.build(start).power.graph;
        if (graph.all.size != 24 || graph.batteries.size != 16)
            throw new AssertionError("incomplete native graph " + graph.all.size);
        for (int i = 0; i < graph.all.size; i++) {
            int expected = i == 0 ? start : in.readInt();
            int observed = graph.all.get(i).pos();
            if (expected != observed)
                throw new AssertionError("member " + members + " Rust=" + expected + " JAR=" + observed);
            members++;
        }
        var cells = new Building[16];
        for (int i = 0; i < cells.length; i++) cells[i] = Vars.world.build(in.readInt());
        for (int step = 1; step <= 480; step++) {
            for (var cell : cells) {
                cell.power.status = in.readFloat();
                cell.enabled = in.readBoolean();
            }
            float stored = in.readFloat(), capacity = in.readFloat();
            if (stored != graph.getBatteryStored() || capacity != graph.getTotalBatteryCapacity())
                throw new AssertionError("balance " + balances + " Rust=" + stored + " JAR=" + graph.getBatteryStored());
            balances++;
            if (step % 120 == 0) body(in, cells[0]);
        }
    }

    private static int links, graphSteps, arrays;

    private static void replaceLinks(DataInputStream input)throws Exception{
        var node = Vars.world.build(input.readInt());
        int count = input.readInt();
        if (node.power.links.size != count) throw new AssertionError("original link count");
        var points = new arc.math.geom.Point2[count];
        for (int i = 0; i < count; i++) {
            int p = input.readInt();
            if (node.power.links.get(i) != p) throw new AssertionError("original link at " + i);
            var target = Vars.world.tile(p);
            points[count - 1 - i] = new arc.math.geom.Point2(target.x - node.tileX(), target.y - node.tileY());
        }
        node.configured(null, points);
        arrays++;
    }

    private static void toggle(DataInputStream input) throws Exception {
        Vars.world.build(input.readInt()).configured(null, Integer.valueOf(input.readInt()));
        links++;
    }

    private static void levels(DataInputStream input, Building[] banks, String phase) throws IOException {
        for (var b : banks) {
            float rust = input.readFloat();
            if (rust != b.power.status)
                throw new AssertionError(phase + " tick=" + graphSteps + " at " + b.pos()
                    + " rust=" + rust + " jar=" + b.power.status);
        }
    }

    private static void checkGraphs(DataInputStream in) throws IOException {
        var seen = new java.util.HashSet<Integer>();
        for (int groups = in.readInt(); groups > 0; groups--) {
            int count = in.readInt(), first = in.readInt();
            var order = Vars.world.build(first).power.graph.all;
            if (count != order.size) throw new AssertionError("graph size " + count + " vs " + order.size);
            for (int j = 0; j < count; j++) {
                int expected = j == 0 ? first : in.readInt();
                if (!seen.add(expected) || order.get(j).pos() != expected)
                    throw new AssertionError("rewire tick=" + graphSteps + " slot=" + j
                        + " rust=" + expected + " jar=" + order.get(j).pos());
            }
        }
        if (seen.size() != 17) throw new AssertionError("incomplete reflow");
    }

    private static void liveLinks(DataInputStream input) throws Exception {
        Groups.clear();
        Vars.world.setGenerating(true);
        Vars.world.resize(40, 40).fill();
        var nodes = new Building[4];
        var banks = new Building[12];
        for (int i = 0; i < 17; i++) {
            var tile = Vars.world.tile(input.readInt());
            tile.setBlock(Vars.content.block(input.readShort()), Team.sharded, 0);
            if (i == 16) continue;
            if (i % 4 == 0) nodes[i / 4] = tile.build;
            else banks[i / 4 * 3 + i % 4 - 1] = tile.build;
        }
        for (var tile : Vars.world.tiles) if (tile.build != null) tile.build.updateProximity();
        Vars.world.setGenerating(false);
        Time.delta = 1f;
        for (int i = 0; i < 13; i++) toggle(input);
        for (int step = 0; step < 480; step++) {
            for (var b : banks) b.power.status = input.readFloat();
            if (step % 15 == 0) {
                toggle(input);
                levels(input, banks, "link change");
                checkGraphs(input);
            }
            if (step % 30 == 14) {
                replaceLinks(input);
                levels(input, banks, "replaced links");
                checkGraphs(input);
            }
            Time.delta = input.readFloat();
            var graphs = new java.util.HashSet<PowerGraph>();
            for (var b : nodes) if (graphs.add(b.power.graph)) b.power.graph.update();
            levels(input, banks, "after graph update");
            if (step % 120 == 119) body(input, banks[0]);
            graphSteps++;
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"grid.bin"))))){
            for(int i=0;i<12;i++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing grid data");
        }
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"diodes.bin"))))){
            for(int i=0;i<12;i++)diodes(in,i);
            if(in.read()!=-1)throw new AssertionError("trailing diode data");
        }
        try (var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0], "grid-order.bin"))))) {
            for (int i = 0; i < 12; i++) mergedGrid(in);
            if (in.read() != -1) throw new AssertionError("trailing grid order data");
        }
        try(var in = new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"grid-links.bin"))))) {
            for (int i = 0; i < 8; i++) liveLinks(in);
            if (in.read() != -1) throw new AssertionError("trailing grid links");
        }
        if(CheckForce.errors!=0)throw new AssertionError("grid mismatches "+CheckForce.errors);
        System.out.printf("OK grid build=%s cases=%d ticks=%d active=%d partial=%d unpowered=%d snapshots=%d diodeTicks=%d changes=%d sensors=%d members=%d balances=%d links=%d graphSteps=%d arrays=%d%n",
            Version.buildString(),cases,ticks,active,partial,unpowered,snapshots,diodeTicks,changes,sensors,members,balances,links,graphSteps,arrays);
    }
}
