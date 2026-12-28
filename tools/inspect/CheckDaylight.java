import arc.util.Time;
import arc.util.io.Reads;
import arc.util.io.Writes;
import java.io.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.Vars;
import mindustry.content.Planets;
import mindustry.core.Version;
import mindustry.game.Universe;
import mindustry.gen.StateSnapshotCallPacket;
import mindustry.world.Tile;
import mindustry.world.blocks.power.PowerGenerator;

/** Sector clocks and panel power, using actual orbital positions and host packets. */
public final class CheckDaylight {
    static int grid, ticks, states, blocks;
    static String context;
    static void select(DataInputStream in) throws Exception {
        var planet=in.readBoolean()?Planets.erekir:Planets.serpulo;
        var sector=planet.sectors.get(in.readShort());
        var rules=Vars.state.rules;
        rules.sector=sector;
        rules.planet=planet;
        rules.lighting=true;
        rules.ambientLight.set(0.1f,0.2f,0.3f,0.375f);
        rules.solarMultiplier=1.25f;
        Vars.universe.setSeconds(in.readFloat());
        context=planet+"-"+sector.id+" t="+Vars.universe.secondsf();
    }
    static void advance(DataInputStream in) throws Exception {
        Time.delta=in.readFloat();
        Vars.universe.updateGlobal();
        Vars.universe.update();
        var r=Vars.state.rules;
        if(in.readBoolean()!=r.lighting) throw new AssertionError(context+" lighting");
        CheckTerrain.equal(context+" ambient",in.readFloat(),r.ambientLight.a);
        CheckTerrain.equal(context+" clock",in.readFloat(),Vars.universe.secondsf());
    }
    static void replay(DataInputStream in) throws Exception {
        Vars.universe=new Universe();
        select(in);
        var panel=CheckGenerators.place((PowerGenerator)Vars.content.block(in.readShort()));
        for(int tick=1;tick<=960;tick++){
            advance(in);
            panel.update();
            CheckTerrain.equal(context+" power t="+tick,in.readFloat(),panel.getPowerProduction());
            ticks++;
            if(tick%3==0){
                var packet=new StateSnapshotCallPacket();
                int length=in.readUnsignedShort();
                packet.read(Reads.get(in),length);
                packet.handled();
                if(packet.timeData!=Vars.universe.seconds() || packet.coreData.length+37!=length){
                    throw new AssertionError(context+" snapshot at "+tick);
                }
                states++;
            }
            if(tick%360==0){
                var bytes=new ByteArrayOutputStream();
                panel.writeSync(Writes.get(new DataOutputStream(bytes)));
                var rust=in.readNBytes(in.readUnsignedShort());
                int mismatch=Arrays.mismatch(rust,bytes.toByteArray());
                if(mismatch>=0)throw new AssertionError(context+" block byte "+mismatch);
                var body=new DataInputStream(new ByteArrayInputStream(rust));
                panel.readSync(Reads.get(body),panel.version());
                if(body.available()!=0)throw new AssertionError("trailing panel bytes");
                blocks++;
            }
        }
        panel.tile.setAir();
    }
    public static void main(String[] args) throws Exception {
        var dir=Path.of(args[0]);
        CheckRoundState.init(dir);
        for(int y=0;y<40;y++)for(int x=0;x<40;x++)
            Vars.world.tiles.set(x,y,new Tile(x,y,33,0,0));
        try(var in=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("daylight.bin"))))){
            if(!in.readUTF().equals(InspectCampaign.sunlight())) throw new AssertionError("orbit metadata");
            for(int i=0;i<364*9;i++){
                select(in);
                advance(in);
                grid++;
            }
            for(int i=0;i<6;i++) replay(in);
            if(in.read()!=-1)throw new AssertionError("trailing daylight fixture");
        }
        System.out.printf("OK daylight build=%s grid=%d ticks=%d states=%d blocks=%d%n",Version.buildString(),grid,ticks,states,blocks);
    }
}
