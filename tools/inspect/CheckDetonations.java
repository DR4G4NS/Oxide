import arc.Core;
import arc.util.Time;
import arc.util.io.Reads;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.*;
import mindustry.logic.*;

/** Run the compiled ExplosionI against indexed units and multiblock walls.
 * Verify each packet independently of the stock damage calculation. */
public final class CheckDetonations {
    static int cases,bodies,injured,immediate,delayed,effects;
    static final String[] names={"px","py","dist","amount","sky","land","full","fx"};

    static int walls(DataInputStream in,Building[] walls,String stage)throws Exception{
        int count=0;
        for(var b:walls){
            CheckForce.same(stage+" "+b.pos(),in.readFloat(),b.health);
            if(b.health<b.maxHealth)count++;
        }
        return count;
    }

    static void packet(DataInputStream in,int team,float[] v)throws Exception{
        var body=new DataInputStream(new ByteArrayInputStream(in.readNBytes(21)));
        var call=new LogicExplosionCallPacket();
        call.read(new Reads(body),21);
        call.handled();
        if(body.available()!=0 || call.team.id!=Math.max(team,0) || call.x!=v[0]*8f || call.y!=v[1]*8f ||
            call.radius!=Math.min(100f,v[2])*8f || call.damage!=v[3] || call.air!=(v[4]!=0) ||
            call.ground!=(v[5]!=0) || call.pierce!=(v[6]!=0) || call.effect!=(v[7]!=0))
            throw new AssertionError("explosion packet "+cases);
        if(call.effect)effects++;
    }

    static void run(DataInputStream in)throws Exception{
        var exec=new LExecutor();
        exec.privileged=true;
        exec.team=Team.sharded;
        exec.load(LAssembler.assemble(in.readUTF(),true));
        if(exec.instructions.length!=1 || !(exec.instructions[0] instanceof LExecutor.ExplosionI))
            throw new AssertionError("failed explosion assembly");
        Building[] walls=new Building[11];
        for(int i=0;i<walls.length;i++){
            var tile=Vars.world.tile(in.readInt());
            tile.setBlock(Vars.content.block(in.readShort()),Team.get(in.readUnsignedByte()),0);
            walls[i]=tile.build;
        }
        Unit[] units=new Unit[16];
        for(int i=0;i<units.length;i++){
            var u=units[i]=Vars.content.unit(in.readShort()).create(Team.get(in.readUnsignedByte()));
            u.id=711+i;
            u.set(80,80);
            u.add();
        }
        for(cases=0;cases<384;cases++){
            for(var b:walls)b.health=b.maxHealth;
            for(var u:units){
                u.set(in.readFloat(),in.readFloat());
                u.health=u.maxHealth;
                u.elevation=in.readFloat();
                u.shield=in.readFloat();
                u.vel.set(in.readFloat(),in.readFloat());
            }
            int team=in.readShort();
            exec.optionalVar("side").setobj(team<0?null:Team.get(team));
            float[] v=new float[names.length];
            for(int i=0;i<v.length;i++){
                v[i]=i<4?in.readFloat():(in.readBoolean()?1f:0f);
                exec.optionalVar(names[i]).setnum(v[i]);
            }
            packet(in,team,v);
            Vars.state.updateId++;
            Vars.state.teams.updateTeamStats();
            Groups.unit.updatePhysics();
            CheckForce.label="case="+cases+" team="+team+" radius="+v[2]+" ground="+v[5]+" full="+v[6];
            exec.runOnce();
            for(var u:units){
                CheckForce.same("health "+u.id,in.readFloat(),u.health);
                CheckForce.same("shield "+u.id,in.readFloat(),u.shield);
                CheckForce.same("vx "+u.id,in.readFloat(),u.vel.x);
                CheckForce.same("vy "+u.id,in.readFloat(),u.vel.y);
                bodies++;
                if(u.health<u.maxHealth)injured++;
            }
            int now=walls(in,walls,"immediate");
            immediate+=now;
            Time.update();
            delayed+=walls(in,walls,"delayed")-now;
        }
    }

    public static void main(String[] args)throws Exception{
        Version.init();
        mindustry.graphics.CacheLayer.init();
        CheckTerrain.init();
        Core.files=new arc.mock.MockFiles();
        Vars.logicVars=new GlobalVars();
        Vars.logicVars.init();
        Vars.state.rules.waves=false;
        Groups.resize(-48,-48,352,352);
        Time.delta=1f;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"detonations.bin"))))){
            run(in);
            if(in.read()!=-1)throw new AssertionError("trailing explosion data");
        }
        if(CheckForce.errors!=0)throw new AssertionError("different blast fields "+CheckForce.errors);
        System.out.printf("OK logic explosions build=%s cases=%d bodies=%d injured=%d immediate=%d delayed=%d effects=%d%n",
            Version.buildString(),cases,bodies,injured,immediate,delayed,effects);
    }
}
