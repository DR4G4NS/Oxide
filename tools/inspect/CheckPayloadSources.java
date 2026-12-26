import arc.math.geom.Vec2;
import arc.util.Time;
import java.io.*;
import java.nio.file.*;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.core.GameState;
import mindustry.core.Version;
import mindustry.game.Team;
import mindustry.gen.Building;
import mindustry.world.blocks.payloads.PayloadSource;
import mindustry.world.blocks.payloads.PayloadSource.PayloadSourceBuild;

/** Verify the rule-sensitive sandbox menu and the payload lifecycle at both ends. */
public final class CheckPayloadSources{
    static int options,ticks,bodies;
    static void options(DataInputStream in)throws Exception{
        var source=(PayloadSource)Vars.content.block(416);
        var r=Vars.state.rules;
        for(var planet:new mindustry.type.Planet[]{Planets.serpulo,Planets.erekir,Planets.sun}){
            r.planet=planet;
            for(int mode=0;mode<8;mode++){
                r.infiniteResources=mode==1;
                r.fog=mode==2;
                r.lighting=mode==3;
                r.editor=mode==4;
                r.allowEditWorldProcessors=mode==5;
                r.blockWhitelist=mode==6;
                r.unitWhitelist=mode==7;
                for(int id:new int[]{236,307,398})r.bannedBlocks.add(Vars.content.block(id));
                for(int id:new int[]{0,20,43})r.bannedUnits.add(Vars.content.unit(id));
                r.env=in.readInt();
                for(var b:Vars.content.blocks()){
                    if(in.readBoolean()!=source.canProduce(b))throw new AssertionError("selection "+planet+" mode="+mode+" "+b);
                    options++;
                }
                for(var u:Vars.content.units()){
                    if(in.readBoolean()!=source.canProduce(u))throw new AssertionError("selection "+planet+" mode="+mode+" "+u);
                    options++;
                }
            }
        }
        Vars.state.rules=new mindustry.game.Rules();
    }
    static void power(DataInputStream in,Building b)throws Exception{
        b.enabled=in.readBoolean();
        if(in.readBoolean())b.applyBoost(1.5f,2f);
    }
    static void check(DataInputStream in,Building t,int tick,int kind,int id)throws Exception{
        try{CheckDucts.check(in,t,tick);}
        catch(AssertionError e){throw new AssertionError("cargo "+kind+"/"+id+" "+e.getMessage());}
        bodies++;
    }
    static void run(DataInputStream in)throws Exception{
        Vars.world.resize(32,32).fill();
        int kind=in.readUnsignedByte(),id=in.readShort(),dir=in.readUnsignedByte(),steps=in.readInt();
        var t=(PayloadSourceBuild)CheckDucts.place(416,0,0,dir);
        Building sink=in.readBoolean()?CheckDucts.place(417,0,5,0):null;
        if(kind==1)t.configBlock=Vars.content.block(id);
        else t.unit=Vars.content.unit(id);
        if(in.readBoolean())t.onCommand(new Vec2(188f,169f));
        Time.clear();Time.time=240f;Time.setInternalTime(240);
        arc.math.Mathf.rand.setSeed(221L);
        for(int tick=1;tick<=steps;tick++){
            CheckDucts.clock(in);
            power(in,t);
            if(sink!=null)power(in,sink);
            t.update();
            if(sink!=null)sink.update();
            check(in,t,tick,kind,id);
            if(sink!=null)check(in,sink,tick,kind,id);
            ticks++;
        }
    }
    public static void main(String[] args)throws Exception{
        Version.init();CheckTerrain.init();
        Vars.state.set(GameState.State.playing);
        Vars.emptyTile=Vars.world.tile(0,0);
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(Path.of(args[0],"payload-sources.bin"))))){
            options(in);
            for(int i=0;i<294;i++)run(in);
            if(in.read()!=-1)throw new AssertionError("trailing payload source input");
        }
        System.out.println("OK sandbox payloads build="+Version.buildString()+" ticks="+ticks+" bodies="+bodies+" options="+options);
    }
}
