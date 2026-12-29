import arc.util.io.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import mindustry.Vars;
import mindustry.ai.UnitCommand;
import mindustry.content.*;
import mindustry.gen.Building;
import mindustry.io.SaveIO;
import mindustry.logic.LVar;
import mindustry.world.blocks.campaign.LandingPad.LandingPadBuild;
import mindustry.world.blocks.defense.turrets.ItemTurret.*;
import mindustry.world.blocks.logic.MemoryBlock.MemoryBuild;
import mindustry.world.blocks.payloads.*;
import mindustry.world.blocks.units.Reconstructor.ReconstructorBuild;
import mindustry.world.blocks.units.UnitFactory.UnitFactoryBuild;

/** Decode under the save registry and encode without it, as for the next joining player. */
final class CheckSavedBuildings {
    static int records,worlds,belts;
    static void readBelts(Path dir)throws IOException{
        String file="belt-read-"+mindustry.core.Version.buildString()+".bin";
        try(var input=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve(file))))){
            while(input.available()>0) {
                var cargo=(BuildPayload)Payload.read(new Reads(input));
                var belt=(mindustry.world.blocks.distribution.Conveyor.ConveyorBuild)cargo.build;
                var encoded=new ByteArrayOutputStream();
                Payload.write(cargo,new Writes(new DataOutputStream(encoded)));
                CheckSavedOrders.compare("loaded belt "+belts,input,encoded.toByteArray(),input.readInt());
                if(input.readFloat()!=belt.minitem)throw new AssertionError("minitem "+belts);
                for(int i=0;i<belt.len;i++){
                    if(input.readShort()!=belt.ids[i].id || input.readFloat()!=belt.xs[i] || input.readFloat()!=belt.ys[i])
                        throw new AssertionError("belt "+belts+" slot "+i);
                }
                belts++;
            }
        }
        if(belts!=864)throw new AssertionError("belt count "+belts);
    }

    static void records(Path dir) throws IOException {
        byte[] bytes=Files.readAllBytes(dir.resolve("mapped-buildings-"+mindustry.core.Version.buildString()+".bin"));
        var writer=SaveIO.getSaveWriter();
        var in=new DataInputStream(new ByteArrayInputStream(bytes));
        writer.readContentHeader(in);
        Vars.content.setTemporaryMapper(null);
        int mismatches=0;
        while(in.available()>0) {
            int block=in.readShort();
            var original=new DataInputStream(new ByteArrayInputStream(in.readNBytes(in.readInt())));
            var expected=in.readNBytes(in.readInt());
            Payload cargo;
            writer.readContentHeader(new DataInputStream(new ByteArrayInputStream(bytes)));
            try {
                cargo=Payload.read(new Reads(original));
                if(cargo==null || original.read()!=-1)throw new AssertionError("payload boundary "+block);
            } finally {
                Vars.content.setTemporaryMapper(null);
            }
            if(cargo instanceof BuildPayload b && b.build instanceof mindustry.world.blocks.logic.LogicBlock.LogicBuild processor)
                processor.afterReadAll();
            var encoded=new ByteArrayOutputStream();
            Payload.write(cargo,new Writes(new DataOutputStream(encoded)));
            byte[] actual=encoded.toByteArray();
            int diff=Arrays.mismatch(expected,actual);
            if(diff>=0){
                mismatches++;
                System.err.println("block "+block+" diff="+diff+" Rust="+sample(expected,diff)+" JAR="+sample(actual,diff));
            }
            records++;
        }
        if(mismatches!=0 || records!=52)throw new AssertionError("building differences "+mismatches+"/"+records);
    }

    static String sample(byte[] b,int i) {
        return b.length+" "+HexFormat.of().formatHex(b,Math.max(0,i-6),Math.min(b.length,i+12));
    }

    static Building cargo(Building carrier) {
        if(!(carrier.getPayload() instanceof BuildPayload cargo))
            throw new AssertionError("missing cargo "+carrier+" stage="+worlds);
        return cargo.build;
    }

    static void verify(String stage) {
        var w=Vars.world;
        var turret=(ItemTurretBuild)w.build(38,91);
        var nested=cargo(cargo(w.build(62,91)));
        var landing=(LandingPadBuild)w.build(54,81);
        var selected=mindustry.core.Version.buildString().equals("160.5") ? Items.lead : Items.silicon;
        var unload=w.build(30,71).config();
        if(unload != selected)throw new AssertionError(stage+" directional unloader "+unload+" vs "+selected);
        if(w.build(30,91).block!=Blocks.invertedSorter || w.build(30,91).config()!=Items.silicon ||
            ((ItemEntry)turret.ammo.peek()).item!=Items.graphite ||
            ((UnitFactoryBuild)w.build(46,91)).command!=UnitCommand.mineCommand ||
            ((ReconstructorBuild)w.build(54,91)).command!=UnitCommand.mineCommand ||
            nested.block!=Blocks.invertedSorter || nested.config()!=Items.silicon ||
            cargo(w.build(30,81)).items.get(Items.silicon)!=17 ||
            cargo(w.build(38,81)).liquids.get(Liquids.oil)!=6.25f ||
            w.build(46,81).config()!=UnitTypes.mace ||
            landing.config!=Items.silicon || landing.arriving!=Items.graphite)
            throw new AssertionError("world registry "+stage);
        var memory=(MemoryBuild)w.build(62,81);
        var index=new LVar("i");
        var value=new LVar("v");
        int i=0;
        for(var object:new Object[]{Items.silicon,Blocks.invertedSorter,Liquids.oil,UnitTypes.mace}){
            index.setnum(i++);
            memory.read(index,value);
            if(value.obj()!=object)throw new AssertionError("memory "+stage+" "+object+" vs "+value.obj());
        }
        worlds++;
    }
    static void check(Path dir)throws IOException{
        arc.Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new mindustry.logic.GlobalVars();
        Vars.logicVars.init();
        records(dir);
        readBelts(dir);
        for(var file:new String[]{"mapped.msav","mapped-"+mindustry.core.Version.buildString()+".msav"}){
            CheckWorldSave.load(dir.resolve(file));
            verify(file);
        }
    }
}
