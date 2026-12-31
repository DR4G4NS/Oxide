import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.StatusEffects;
import mindustry.gen.*;

final class CheckPilotFields {
    static void run(String dir)throws Exception{
        int errors=0,hits=0,boosts=0;
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(dir,"avatar-field-turns.bin"))))){
            for(int n=0;n<108;n++){
                CheckFieldTurns.ocean();
                int kind=in.readShort(),field=in.readShort();
                boolean loaded=in.readBoolean(),first=in.readBoolean();
                int id=in.readInt(),owner=in.readInt();
                float shield=in.readFloat();
                var team=mindustry.game.Team.get(field==33?2:1);
                if(first)CheckFieldTurns.unit(owner,field,1,64,128,0);
                var p=Player.create();
                p.id=73;
                p.name="authority";
                p.team(team);
                p.con=new CheckPlayerMotion.Local();
                p.con.player=p;
                p.add();
                var ship=Vars.content.unit(kind).create(team);
                ship.id=id;
                ship.set(112,128);
                ship.spawnedByCore=true;
                ship.shield=shield;
                if(loaded)((Payloadc)ship).addPayload(new mindustry.world.blocks.payloads.UnitPayload(Vars.content.unit(0).create(team)));
                ship.add();
                ship.updateLastPosition();
                p.unit(ship);
                ship.snapSync();
                if(!first)CheckFieldTurns.unit(owner,field,1,64,128,0);
                if(!ship.isRemote())throw new AssertionError("unowned ship");
                for(int tick=0;tick<4;tick++){
                    CheckFieldTurns.step();
                    if(loaded && !((Payloadc)ship).hasPayload())throw new AssertionError("lost cargo");
                    float charged=ship.getDuration(StatusEffects.electrified);
                    float boosted=ship.getDuration(StatusEffects.overclock);
                    if(charged>0)hits++;
                    if(boosted>0)boosts++;
                    int index=0;
                    for(float value:new float[]{ship.health,ship.shield,charged,boosted}){
                        float rust=in.readFloat();
                        if(!(Math.abs(value-rust)<0.0005f)){
                            errors++;
                            if(errors<=10)System.err.println("kind="+kind+" field="+field+" first="+first+" shield="+shield+" tick="+tick+" #"+index+" Rust="+rust+" JAR="+value);
                        }
                        index++;
                    }
                }
            }
            if(in.read()!=-1)throw new AssertionError("trailing pilot field data");
        }
        System.out.println("Pilot fields cases=108 ticks=432 charged="+hits+" boosted="+boosts);
        if(hits!=144 || boosts!=216)throw new AssertionError("pilot coverage");
        if(errors!=0)throw new AssertionError(errors+" divergent readings");
    }
}
