import arc.net.Connection;
import arc.net.NetListener;
import java.io.*;
import java.nio.*;
import java.nio.file.*;
import java.util.Arrays;
import mindustry.net.ArcNetProvider;
import mindustry.net.Packets.*;

/** Capture the real ArcConnection's incremental stream writes. Each call
 * gets one idle callback, so a partial final chunk has to release the sender. */
final class CheckWorldStreams extends Connection {
    private final DataInputStream input;
    private final ByteBuffer buffer=ByteBuffer.allocate(4096);
    private NetListener sender;
    private int starts,chunks,bytes;
    CheckWorldStreams(DataInputStream input){this.input=input;}

    @Override public boolean isIdle(){return false;}
    @Override public void addListener(NetListener listener){
        if(sender!=null)throw new AssertionError("overlapping idle writers");
        sender=listener;
    }
    @Override public void removeListener(NetListener listener){
        if(sender!=listener)throw new AssertionError("wrong idle writer");
        sender=null;
    }
    @Override public int sendTCP(Object packet){
        if(packet instanceof StreamBegin begin){
            starts++;
            bytes+=begin.total;
        }else if(packet instanceof StreamChunk){
            chunks++;
        }else throw new AssertionError("unexpected packet "+packet);
        buffer.clear();
        CheckRegistry.codec.write(buffer,packet);
        int n=buffer.position();
        try{
            int expected=input.readUnsignedShort();
            var rust=input.readNBytes(expected);
            var jar=Arrays.copyOf(buffer.array(),n);
            if(rust.length!=expected||!Arrays.equals(rust,jar))
                throw new AssertionError("stream "+starts+" frame "+(starts+chunks)+" mismatch at "+
                    Arrays.mismatch(rust,jar)+" Rust="+Arrays.toString(Arrays.copyOf(rust,Math.min(14,rust.length)))+
                    " JAR="+Arrays.toString(Arrays.copyOf(jar,Math.min(14,n))));
        }catch(IOException ex){throw new UncheckedIOException(ex);}
        return n+2;
    }

    static void verify(Path dir)throws Exception{
        var provider=new ArcNetProvider();
        try(var input=new DataInputStream(new BufferedInputStream(Files.newInputStream(dir.resolve("streams.bin"))))){
            var sink=new CheckWorldStreams(input);
            var link=provider.new ArcConnection("127.0.0.1",sink);
            int count=input.readInt();
            for(int i=0;i<count;i++){
                int size=input.readInt();
                var src=input.readNBytes(size);
                if(src.length!=size)throw new EOFException();
                var media=new WorldStream();
                media.stream=new ByteArrayInputStream(src);
                link.sendStream(media);
                int limit=size/1024+3;
                while(sink.sender!=null&&limit-->0)sink.sender.idle(sink);
                if(sink.sender!=null)throw new AssertionError("idle sender never finished");
            }
            if(input.read()!=-1||sink.starts!=count||count!=12)throw new AssertionError("incomplete stream comparison");
            System.out.printf("OK world streams starts=%d chunks=%d bytes=%d%n",sink.starts,sink.chunks,sink.bytes);
        }finally{
            provider.dispose();
        }
    }
}
