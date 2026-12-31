import arc.Events;
import arc.files.Fi;
import arc.util.*;
import java.io.*;
import java.lang.reflect.Field;
import java.nio.file.*;
import java.time.*;
import java.time.format.DateTimeFormatter;
import mindustry.core.GameState.State;
import mindustry.core.Version;
import mindustry.game.EventType.*;
import mindustry.gen.*;
import mindustry.io.SaveIO;
import mindustry.net.Administration.Config;
import static mindustry.Vars.*;

/** Shared Arc timers and save reader on desktop. On the dedicated JAR
 * execute the registered Trigger and the real console handlers as well. */
public final class CheckHosting {
    static void eq(String what,Object rust,Object jar){CheckRoundState.eq(what,rust,jar);}
    static CommandHandler commands;
    static Object server;
    static Field pause;
    static int saves, restores, steps, opens;
    static boolean observeHostPort;
    static int logs,socketReplies,settings,startupPort;
    static void settings(Path root) throws Exception {
        try(var in=new DataInputStream(Files.newInputStream(root.resolve("settings.bin")))){
            int count=in.readUnsignedByte();
            eq("configuration count",count,Config.all.size);
            for(int pass=0;pass<2;pass++){
                java.util.Set<String> seen=new java.util.HashSet<>();
                for(int i=0;i<count;i++){
                    String key=in.readUTF(),command=in.readUTF(),expected=in.readUTF();
                    Config setting=Config.all.find(c->c.name.equals(key));
                    if(setting==null || !seen.add(key))throw new AssertionError("invalid setting "+key);
                    if(commands!=null){
                        Log.level=Log.LogLevel.err;
                        commands.handleMessage(command);
                        eq(command,expected,String.valueOf(setting.get()));
                    }
                    if(pass==1)eq("reset "+key,expected,String.valueOf(setting.defaultValue));
                    settings++;
                }
            }
            eq("end of settings",-1,in.read());
        }
    }
    static void numbers(Path root) throws Exception {
        if(commands == null) return; // Only the server JAR registers console commands.
        int oldLimit = netServer.admins.getPlayerLimit();
        var previous = new java.util.HashMap<Config, Integer>();
        try(var in = new DataInputStream(Files.newInputStream(root.resolve("numbers.bin")))){
            int count = in.readUnsignedByte();
            eq("numeric edits", 17, count);
            for(int i = 0; i < count; i++){
                String command = in.readUTF();
                Config option = null;
                if(command.startsWith("config ")){
                    String key = command.split(" ")[1];
                    option = Config.all.find(c -> c.name.equals(key));
                    previous.putIfAbsent(option, option.num());
                }
                commands.handleMessage(command);
                int value = option == null ? netServer.admins.getPlayerLimit() : option.num();
                eq(command, in.readInt(), value);
            }
            eq("end of numeric edits", -1, in.read());
            System.out.println("OK console numbers=" + count);
        }finally{
            previous.forEach((key, value) -> key.set(value));
            netServer.admins.setPlayerLimit(oldLimit);
        }
    }

    static void localSocket() throws Exception {
        if(server==null)return;
        Config.logging.set(false);
        Config.socketInputAddress.set("127.0.0.1");
        Config.socketInputPort.set(0);
        Log.level=Log.LogLevel.info;
        Config.socketInput.set(true);
        try{
            java.net.ServerSocket endpoint=null;
            for(int i=0;i<300;i++){
                endpoint=(java.net.ServerSocket)CheckRegistry.field(server,"serverSocket");
                if(endpoint!=null && endpoint.isBound())break;
                Thread.sleep(10);
            }
            if(endpoint==null || !endpoint.isBound() || !endpoint.getInetAddress().isLoopbackAddress())
                throw new AssertionError("missing local command endpoint");
            try(var client=new java.net.Socket("127.0.0.1",endpoint.getLocalPort())){
                client.setSoTimeout(5000);
                client.getOutputStream().write("config name Screen only\r\nconfig name\n".getBytes(java.nio.charset.StandardCharsets.UTF_8));
                var input=new BufferedReader(new InputStreamReader(client.getInputStream(),java.nio.charset.StandardCharsets.UTF_8));
                for(String expected: new String[]{"name set to Screen only.","'name' is currently Screen only."}){
                    String actual=input.readLine();
                    if(actual==null)throw new EOFException("server command response");
                    // Platform-dependent TTY highlighting is not part of the command text.
                    eq("socket response",expected,actual.replaceAll("\\x1B\\[[0-9;]*m",""));
                    socketReplies++;
                }
            }
        }finally{
            // Allow the peer EOF to reach the next accept before shutdown.
            // Closing between readLine and accept races JDK socket cleanup.
            var worker=(Thread)CheckRegistry.field(server,"socketThread");
            if(worker!=null){
                for(int i=0;i<100 && worker.isAlive();i++){
                    if(java.util.Arrays.stream(worker.getStackTrace()).anyMatch(f->
                            f.getClassName().equals("java.net.ServerSocket") && f.getMethodName().equals("accept")))break;
                    Thread.sleep(5);
                }
            }
            Config.socketInput.set(false);
            if(worker!=null){
                worker.join(2000);
                eq("listener terminated",false,worker.isAlive());
            }
        }
    }

    static void journal(Path root) throws Exception {
        try(var in=new DataInputStream(Files.newInputStream(root.resolve("journal.bin")))){
            eq("logging",in.readBoolean(),Config.logging.defaultValue);
            eq("byte limit",in.readInt(),Config.maxLogLength.defaultValue);
            eq("debug",in.readBoolean(),Config.debug.defaultValue);
            eq("socket default",in.readBoolean(),Config.socketInput.defaultValue);
            eq("loopback",in.readUTF(),Config.socketInputAddress.defaultValue);
            eq("command port",in.readInt(),Config.socketInputPort.defaultValue);
            if(server==null)return;
            var type=server.getClass();
            var selected=type.getField("currentLogFile");
            var folder=type.getField("logFolder");
            var append=type.getMethod("logToFile",String.class);
            var target=new Fi(Files.createTempDirectory(root,"operator-").toFile());
            folder.setAccessible(true);
            folder.set(server,target);
            selected.set(server,null);
            int steps=in.readUnsignedByte();
            for(int i=0;i<steps;i++){
                Config.maxLogLength.set(in.readInt());
                var text=in.readUTF();
                if(in.readBoolean())selected.set(server,null);
                append.invoke(server,text);
                eq("slot at "+i,in.readUTF(),((Fi)selected.get(server)).name());
                logs++;
            }
            int count=in.readUnsignedByte();
            eq("total files",count,target.list().length);
            for(int i=0;i<count;i++){
                String data=target.child("log-"+i+".txt").readString();
                int cut=data.indexOf("[End of log file. Date: ");
                eq("entries "+i,in.readUTF(),cut<0?data:data.substring(0,cut));
                eq("footer "+i,in.readBoolean(),cut>=0);
            }
            eq("end of journal",-1,in.read());
            Config.maxLogLength.set(Config.maxLogLength.defaultValue);
        }
    }

    static void init(Path root) throws Exception {
        var folder=Files.createTempDirectory(root,"hosting-");
        CheckRoundState.init(folder);
        dataDirectory=new Fi(folder.toFile());
        customMapDirectory=dataDirectory.child("maps");
        saveDirectory=dataDirectory.child("saves");
        waves=new mindustry.game.Waves();
        tree=new mindustry.core.FileTree();
        maps=new mindustry.maps.Maps();
        mods=new mindustry.mod.Mods();
        state.map=new mindustry.maps.Map(customMapDirectory.child("test file.msav"),40,40,
            arc.struct.StringMap.of("name","checking"),false,1);
        netServer=new mindustry.core.NetServer(){
            @Override public void openServer(){
                opens++;
                // Only the final host commands have the recording provider.
                if(observeHostPort) super.openServer();
            }
        };
        eq("pause default",false,Config.autoPause.bool());
        eq("enabled default",false,Config.autosave.bool());
        eq("spacing default",300,Config.autosaveSpacing.num());
        eq("amount default",10,Config.autosaveAmount.num());
        try(var input=new DataInputStream(Files.newInputStream(root.resolve("startup.bin")))){
            eq("default port",input.readInt(),Config.port.num());
            eq("empty startup",input.readUTF(),Config.startCommands.string());
            Config.startCommands.set(input.readUTF());
            if(CheckHosting.class.getResource("/mindustry/server/ServerControl.class")!=null){
                Class<?> cls=Class.forName("mindustry.server.ServerControl");
                server=cls.getConstructor(String[].class).newInstance((Object)new String[0]);
                commands=(CommandHandler)cls.getField("handler").get(server);
                pause=cls.getDeclaredField("autoPaused");
                pause.setAccessible(true);
                eq("startup port",input.readInt(),Config.port.num());
                eq("next launch",input.readUTF(),Config.startCommands.string());
                eq("welcome",input.readUTF(),Config.motd.string());
                eq("presence",input.readBoolean(),Config.showConnectMessages.bool());
                eq("dedicated shuffle",input.readUTF(),maps.getShuffleMode().name());
                eq("end of startup",-1,input.read());
            }
        }
        startupPort=Config.port.num();
        Log.level=Log.LogLevel.err;
        Config.autosaveSpacing.set(2);
        Time.time=0f;
        state.set(State.playing);
        CheckCampaign.loadWorld();
    }
    static void timeline(DataInputStream in) throws Exception {
        var timer=new Interval();
        timer.reset(0,120f);
        boolean before=false;
        int total=in.readUnsignedByte();
        for(;steps<total;steps++){
            CheckRoundState.context="frame "+steps;
            Time.time=in.readFloat();
            int spacing=in.readInt();
            boolean saving=in.readBoolean(), automatic=in.readBoolean(), empty=in.readBoolean();
            int manual=in.readByte();
            boolean paused=in.readBoolean(), owner=in.readBoolean(), due=in.readBoolean();
            if(manual>=0)before=manual==1;
            eq("interval",due,!before && saving && timer.get(spacing*60f));
            before=paused;
            if(due)saves++;
            if(server==null)continue;
            saveDirectory=dataDirectory.child("step-"+steps);
            saveDirectory.mkdirs();
            Groups.player.clear();
            if(!empty)Groups.player.add(Player.create());
            Config.autoPause.set(automatic);
            Config.autosave.set(saving);
            Config.autosaveSpacing.set(spacing);
            if(manual>=0)commands.handleMessage(manual==1 ? "pause on" : "pause off");
            Events.fire(Trigger.update);
            eq("paused",paused,state.isPaused());
            eq("automatic owner",owner,pause.getBoolean(server));
            var files=saveDirectory.findAll(f->f.name().startsWith("auto_test_file_"));
            eq("saved",due?1:0,files.size);
            if(due)eq("valid",true,SaveIO.isSaveValid(files.first()));
        }
        Groups.player.clear();
    }
    static void selection(DataInputStream in) throws Exception {
        boolean tied=in.readBoolean();
        int answer=in.readUnsignedByte();
        CheckRoundState.context="tied="+tied;
        saveDirectory=dataDirectory.child("selection-"+tied);
        saveDirectory.mkdirs();
        for(int id:new int[]{10,11,12,13}){
            var file=saveDirectory.child("auto_"+id+".msav");
            state.wave=id;
            SaveIO.save(file);
            long date=1795000000000L+(id==12 ? 0 : id)*(tied ? 1L : 500000L);
            eq("file time",true,file.file().setLastModified(date));
        }
        var files=saveDirectory.findAll(f->f.name().startsWith("auto_"));
        int expected=tied?Integer.parseInt(files.get(answer).nameWithoutExtension().substring(5)):answer;
        var pick=files.min(Fi::lastModified);
        eq("choice","auto_"+expected+".msav",pick.name());
        state.set(State.menu);
        state.wave=0;
        if(server!=null){
            commands.handleMessage("loadautosave");
            eq("opened",restores+1,opens);
        }else{
            SaveIO.load(pick);
        }
        CheckCampaign.stopPathfinder();
        eq("restored",expected,state.wave);
        restores++;
        if(server==null)return;
        commands.handleMessage("config autosaveAmount 3");
        commands.handleMessage("config autosaveSpacing 0");
        commands.handleMessage("config autosave true");
        Events.fire(Trigger.update);
        files.sort(f -> -f.lastModified());
        var kept=saveDirectory.findAll(f->f.name().startsWith("auto_"));
        eq("retention",3,kept.size);
        for(int i=0;i<2;i++)eq("kept "+files.get(i).name(),true,kept.contains(files.get(i)));
    }
    public static void main(String[] args)throws Exception{
        var root=Path.of(args[0]);
        init(root);
        try(var in=new DataInputStream(Files.newInputStream(root.resolve("hosting.bin")))){
            timeline(in);
            selection(in);
            selection(in);
            var format=DateTimeFormatter.ofPattern("MM-dd-yyyy_HH-mm-ss").withZone(ZoneOffset.UTC);
            int dates=in.readUnsignedByte();
            for(int i=0;i<dates;i++){
                var time=Instant.ofEpochSecond(in.readLong());
                eq("stamp "+time,in.readUTF(),format.format(time));
            }
            eq("end",-1,in.read());
        }
        SaveIO.load(new Fi(root.resolve("autosaved.msav").toFile()));
        CheckCampaign.stopPathfinder();
        eq("Oxide save",47,state.wave);
        journal(root);
        localSocket();
        settings(root);
        numbers(root);
        int wave = state.wave;
        observeHostPort=true;
        if(commands!=null) CheckMapRotation.commands(commands);
        System.out.println("OK hosting build="+Version.buildString()+" steps="+steps+" saves="+saves+
            " restores="+restores+" wave="+wave+" serverCommands="+opens+" startupPort="+startupPort+" logEntries="+logs+" replies="+socketReplies+" settings="+settings);
    }
}
