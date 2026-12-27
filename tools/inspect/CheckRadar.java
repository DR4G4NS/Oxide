import arc.Core;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.ai.types.LogicAI;
import mindustry.content.*;
import mindustry.core.Version;
import mindustry.entities.units.AIController;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;
import mindustry.world.Tile;
import mindustry.world.blocks.defense.ForceProjector.ForceBuild;

/** Assemble identical mlog and compare every radar output and control clock
 * as units, filters, sources and signal ranges change. */
public final class CheckRadar {
    static int cases,outputs,buildings,units,acquired,errors;
    static final int width=28;
    static String label;
    static String[] statements;

    static void spawn(DataInputStream in,Tile[] blocks,Unit[] bodies)throws Exception{
        for(int i=0;i<blocks.length;i++){
            var tile=blocks[i]=Vars.world.tile(in.readInt());
            tile.setBlock(Vars.content.block(in.readShort()),Team.get(in.readUnsignedByte()),0);
            if(i==1)tile.build.handleItem(tile.build,Items.graphite);
        }
        for(int i=0;i<bodies.length;i++){
            var u=bodies[i]=Vars.content.unit(in.readShort()).create(Team.get(in.readUnsignedByte()));
            int status=in.readShort();
            boolean player=in.readBoolean();
            u.id=700+i;
            u.set(128f,72f);
            u.add();
            if(status>=0){
                u.controller(new AIController(){@Override public void updateUnit(){}});
                u.apply(Vars.content.statusEffects().get(status),10000f);
                u.update();
            }
            if(!u.isAdded())throw new AssertionError("radar test unit removed "+u);
            if(player){
                var pilot=Player.create();
                pilot.team(u.team);
                pilot.unit(u);
            }
        }
    }

    static void compare(DataInputStream in,LExecutor exec,Unit[] bodies)throws Exception{
        for(int i=0;i<width;i++){
            var out=exec.optionalVar("out"+i);
            if(out==null || !out.isobj)throw new AssertionError(label+" missing object result "+i);
            Unit found=(Unit)out.obj();
            int expected=in.readInt();
            int actual=found==null?-1:found.id;
            if(expected!=actual && errors++<20)System.err.println(label+" "+statements[i]+" Rust="+expected+" stock="+actual);
            outputs++;
            if(actual>=0){if(i%2==0)buildings++;else units++;}
        }
        for(int i=0;i<2;i++){
            float ttl=bodies[i].controller() instanceof LogicAI ai?ai.controlTimer:-1;
            float expected=in.readFloat();
            if(ttl!=expected && errors++<20)System.err.println(label+" ttl "+i+" Rust="+expected+" stock="+ttl);
            if(ttl==600f)acquired++;
        }
    }

    static void run(DataInputStream in,String code)throws Exception{
        Groups.clear();
        Time.clear();
        Time.time=0f;
        Time.setInternalTime(0);
        Time.delta=1f;
        Groups.resize(-48,-48,352,352);
        Vars.world.resize(32,32).fill();
        Vars.world.tiles.set(16,9,new Tile(16,9,Blocks.stone.id,0,0));
        Vars.state.rules.unitCap=1000;
        Vars.state.rules.waves=false;
        boolean privileged=in.readBoolean();
        var blocks=new Tile[7];
        var bodies=new Unit[36];
        spawn(in,blocks,bodies);
        var exec=new LExecutor();
        exec.privileged=privileged;
        exec.team=blocks[0].team();
        exec.load(LAssembler.assemble(code,privileged));
        exec.thisv.setconst(blocks[0].build);
        if(exec.instructions.length!=width)throw new AssertionError("program size");
        for(var op:exec.instructions)if(!(op instanceof LExecutor.RadarI))throw new AssertionError("radar assembly "+op);
        for(int tick=1;tick<=780;tick++){
            Time.time=tick;
            Time.setInternalTime(tick);
            Vars.state.updateId++;
            for(int i=0;i<2;i++)if(bodies[i].controller() instanceof LogicAI ai)ai.updateMovement();
            if(in.readBoolean()){
                blocks[1].setBlock(Blocks.air);
                blocks[1].setBlock(Blocks.duo,exec.team,0);
                blocks[1].build.handleItem(blocks[1].build,Items.graphite);
            }
            int source=in.readUnsignedByte();
            label="privileged="+privileged+" tick="+tick+" source="+source;
            exec.optionalVar("source").setobj(blocks[source].build);
            exec.unit.setconst(bodies[in.readInt()-700]);
            exec.optionalVar("direction").setnum(in.readFloat());
            var field=(ForceBuild)blocks[6].build;
            field.radscl=in.readFloat();
            field.phaseHeat=in.readFloat();
            for(var u:bodies){
                u.set(in.readFloat(),in.readFloat());
                u.elevation=in.readFloat();
                u.health=in.readFloat();
                u.shield=in.readFloat();
            }
            Vars.state.teams.updateTeamStats();
            for(int i=0;i<width;i++)exec.runOnce();
            compare(in,exec,bodies);
        }
        cases++;
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"radars.bin"))))){
            String code=in.readUTF();
            statements=code.split("\n");
            for(int i=0;i<2;i++)run(in,code);
            if(in.read()!=-1)throw new AssertionError("trailing radar data");
        }
        if(errors!=0)throw new AssertionError("mismatches "+errors);
        System.out.printf("OK logic radar build=%s cases=%d outputs=%d buildings=%d units=%d acquired=%d%n",
            Version.buildString(),cases,outputs,buildings,units,acquired);
    }
}
