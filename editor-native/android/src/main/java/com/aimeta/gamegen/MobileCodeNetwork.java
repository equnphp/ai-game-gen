package com.aimeta.gamegen;

import java.net.*;
import java.util.*;
import java.io.*;
import android.util.Base64;
import static java.nio.charset.StandardCharsets.US_ASCII;

/** musl 无法使用 Android 系统 DNS。只把本次 OpenCode 到固定模型域名的 TLS 字节流
 * 接到 Android 解析的同名地址；TLS 验证、请求、凭据和用量全部仍由官方进程处理。 */
final class MobileCodeNetwork implements AutoCloseable {
    private static final String HOST="open.bigmodel.cn";
    private final String password=UUID.randomUUID().toString();
    private final ServerSocket local;
    private final Set<Socket> sockets=Collections.synchronizedSet(new HashSet<>());
    MobileCodeNetwork() throws IOException {
        local=new ServerSocket(0,3,InetAddress.getByName("127.0.0.1"));
        new Thread(this::serve,"gg-oc-dns").start();
    }
    String proxy(){return "http://gg:"+password+"@127.0.0.1:"+local.getLocalPort();}
    private void serve(){
        try {
            while(!local.isClosed()) {
                Socket s=local.accept();
                if(local.isClosed() || sockets.size()>=6) {s.close();continue;}
                sockets.add(s);
                new Thread(()->relay(s),"gg-oc-connect").start();
            }
        }catch(IOException ignored){}
    }
    private void relay(Socket s){
        Socket peer=new Socket();
        sockets.add(peer);
        try(Socket request=s;Socket remote=peer){
            if(local.isClosed())return;
            request.setSoTimeout(4000);
            InputStream in=request.getInputStream();
            StringBuilder h=new StringBuilder();
            while(h.length()<4096){
                int c=in.read();
                if(c<0||c>127)return;
                h.append((char)c);
                if(c==10 && h.length()>=4 && h.substring(h.length()-4).equals("\r\n\r\n"))break;
            }
            String header=h.toString();
            String expected="Basic "+Base64.encodeToString(("gg:"+password).getBytes(US_ASCII),Base64.NO_WRAP);
            if(!header.endsWith("\r\n\r\n") || !header.startsWith("CONNECT "+HOST+":443 HTTP/1.1\r\n"))return;
            boolean allowed=false;
            for(String line:header.split("\r\n")) {
                int i=line.indexOf(':');
                if(i>0 && line.substring(0,i).equalsIgnoreCase("Proxy-Authorization")
                    && line.substring(i+1).trim().equals(expected))allowed=true;
            }
            if(!allowed)return;
            remote.connect(new InetSocketAddress(HOST,443),10000);
            request.setSoTimeout(72000); remote.setSoTimeout(72000);
            request.getOutputStream().write("HTTP/1.1 200 Connection Established\r\n\r\n".getBytes(US_ASCII));
            new Thread(()->pipe(request,remote),"gg-oc-write").start();
            pipe(remote,request);
        } catch(IOException ignored){}finally{sockets.remove(s);sockets.remove(peer);}
    }
    private static void pipe(Socket a,Socket b){
        try{
            byte[] buf=new byte[16384];InputStream in=a.getInputStream();OutputStream out=b.getOutputStream();
            for(int n;(n=in.read(buf))>=0;)out.write(buf,0,n);
            b.shutdownOutput();
        }catch(IOException ignored){}
    }
    @Override public void close(){
        try{local.close();}catch(IOException ignored){}
        for(Socket s:sockets.toArray(new Socket[0]))try{s.close();}catch(IOException ignored){}
    }
}
