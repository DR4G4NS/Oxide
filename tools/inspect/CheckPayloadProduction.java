import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.core.GameState;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.world.blocks.payloads.*;
import mindustry.world.blocks.payloads.Constructor.ConstructorBuild;
import mindustry.world.blocks.payloads.PayloadDeconstructor.PayloadDeconstructorBuild;

/** Feed the same inputs into initialized blocks and compare every sync body. */
public final class CheckPayloadProduction{
    static int filters,admissions,ticks,entries;
    static void filter(DataInputStream in)throws Exception{
        var r=Vars.state.rules;
        for(var planet: new mindustry.type.Planet[]{Planets.serpulo,Planets.erekir,Planets.sun}){
            r.planet=planet;
            for(int mode=0;mode<5;mode++){
                r.infiniteResources=mode==1||mode==3;
                r.fog=mode==2||mode==3;
                r.editor=mode==3;
                r.blockWhitelist=mode==4;
                for(int id:new int[]{236,307,397})r.bannedBlocks.add(Vars.content.block(id));
                for(int id:new int[]{406,407}){
                    var producer=(Constructor)Vars.content.block(id);
                    for(var b:Vars.content.blocks()){
                        if(in.readBoolean()!=producer.canProduce(b))throw new AssertionError("filter "+producer+" "+b+" planet="+planet+" mode="+mode);
                        filters++;
                    }
                }
            }
        }
        r.bannedBlocks.clear();r.blockWhitelist=false;
        for(int id:new int[]{404,405}){
            var t=(PayloadDeconstructorBuild)CheckDucts.place(id,0,0,0);
            var source=new BuildPayload(Vars.content.block(216),Team.sharded).build;
            for(int stored:new int[]{0,25,93,99,250,315}){
                for(var i:Vars.content.items())t.items.set(i,stored);
                for(float cost:new float[]{0.5f,1f,2f}){
                    r.buildCostMultiplier=cost;
                    for(var b:Vars.content.blocks()){
                        if(!b.hasBuilding())continue;
                        var item=new BuildPayload(b,Team.sharded);
                        for(boolean local:new boolean[]{false,true}){
                            if(in.readBoolean()!=t.acceptPayload(local?t:source,item))throw new AssertionError("admission "+t.block+" "+b+" stored="+stored+" cost="+cost+" local="+local);
                            admissions++;
                        }
                    }
                }
            }
        }
    }
    static void entry(DataInputStream in)throws Exception{
        for(int id:new int[]{380,389,393,402,403,404,405,417}){
            Vars.world.resize(32,32).fill();
            var holder=CheckDucts.place(id,0,0,0);
            for(int kind:new int[]{0,1,2,4,15,20,38,39,43,49}){
                var u=Vars.content.unit(kind).create(Team.sharded);
                var cargo=new UnitPayload(u);
                for(float height:new float[]{0f,1f}){
                    u.elevation(height);
                    for(float[] d:new float[][]{{0,0},{-12,0},{12,0},{20,4},{21,4},{23,2},{29,4},{33,0},{48,0}}){
                        u.set(128+d[0],128+d[1]);
                        boolean oxide=in.readBoolean();
                        boolean jar=holder.canControlSelect(u)&&holder.acceptPayload(holder,cargo);
                        if(oxide!=jar)throw new AssertionError("entry "+holder.block+" "+u.type+" at="+u.x+","+u.y+" height="+height+" Oxide="+oxide);
                        entries++;
                    }
                }
            }
        }
    }
    static void sample(DataInputStream in)throws Exception{
        Vars.world.resize(32,32).fill();
        int id=in.readShort();
        int content=in.readShort();
        var block=content<0?null:Vars.content.block(content);
        float cost=Vars.state.rules.buildCostMultiplier=in.readFloat();
        var t=CheckDucts.place(id,0,0,in.readUnsignedByte());
        int steps=in.readInt();
        Time.clear();Time.time=240;Time.setInternalTime(240);
        if(t instanceof ConstructorBuild c){
            c.recipe=block;
            for(var s:block.requirements)c.items.add(s.item,(int)Math.ceil(s.amount*cost));
            if(steps>3)c.items.remove(block.requirements[0].item,1);
            c.progress=in.readFloat();
        }else{
            var source=new BuildPayload(Vars.content.block(216),Team.sharded).build;
            source.set(112f,120f);
            if(content<0){
                var r=Vars.state.rules;
                r.unitCostMultiplier=cost;
                r.teams.get(Team.sharded).unitCostMultiplier=0.75f;
                Payload p=Payload.read(arc.util.io.Reads.get(in));
                if(!(p instanceof UnitPayload up)||up.unit.type.id!=-content-1||!t.acceptPayload(t,p))
                    throw new AssertionError("unit admission "+content);
                t.handlePayload(source,p);
            }else{
                t.handlePayload(source,new BuildPayload(block,Team.sharded));
            }
        }
        arc.math.Mathf.rand.setSeed(12485L);
        for(int tick=1;tick<=steps;tick++){
            CheckDucts.clock(in);
            t.power.status=in.readFloat();
            t.enabled=in.readBoolean();
            if(in.readBoolean())t.applyBoost(1.5f,2f);
            int restore=in.readShort();
            if(restore>=0)t.items.add(Vars.content.item(restore),1);
            boolean demand=in.readBoolean();
            boolean consumes=t.block.consPower.requestedPower(t)>0;
            t.update();
            if(demand!=(t.shouldConsumePower&&consumes))throw new AssertionError("power "+t.block+" "+block+" tick="+tick+" server="+demand);
            try{CheckDucts.check(in,t,tick);}
            catch(AssertionError e){throw new AssertionError("cargo "+content+" "+e.getMessage());}
            ticks++;
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();CheckTerrain.init();
        Vars.state.set(GameState.State.playing);
        Vars.emptyTile=Vars.world.tile(0,0);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"payload-production.bin"))))){
            filter(in);entry(in);
            for(int i=0;i<120;i++)sample(in);
            if(in.read()!=-1)throw new AssertionError("trailing producer data");
        }
        System.out.println("OK payload production build="+Version.buildString()+" ticks="+ticks+" filters="+filters+" admissions="+admissions+" entries="+entries);
    }
}
