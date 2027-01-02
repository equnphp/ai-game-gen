package com.aimeta.gamegen;

import android.content.Context;
import android.os.SystemClock;
import android.system.Os;
import android.util.Base64;
import android.util.Log;
import java.io.*;
import java.net.*;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.util.*;
import java.util.concurrent.*;
import java.util.regex.*;
import org.json.*;
import static java.nio.charset.StandardCharsets.*;

/** 真正的官方 OpenCode 随安装包启动。GameGen 只对本进程的一次性回环服务发送任务。
 * 项目、密钥、历史消息不交给外部进程目录，模型凭据只从本机 Keystore 读取。
 */
final class MobileCode implements Runnable {
    private static final String TAG = "GameGenOpenCode";
    // 计费对象、TLS 出口与回执固定到同一方舟模型。不能回退到曾授权的其他供应商。
    static final String HOST = "ark.cn-beijing.volces.com";
    static final String BASE = "https://" + HOST + "/api/v3";
    static final String MODEL = "deepseek-v4-1-flash-261214";
    private static final String PROVIDER = "gamegen-ark";
    private static final String KEY_ENV = "GAMEGEN_ARK_CALL_KEY";
    private static final Pattern LISTEN = Pattern.compile("listening on http://127\\.0\\.0\\.1:(\\d{1,5})\\b");
    private static MobileCode current;
    private final Context app;
    private final String id;
    private String prompt;
    private final long deadline = SystemClock.elapsedRealtime() + 86500;
    private final String password = random(), user = "gg-" + random();
    private final String auth = "Basic " + b64(user + ":" + password);
    private final CountDownLatch ready = new CountDownLatch(1);
    private volatile String snapshot;
    private volatile boolean finished, cancel, submitted, bad;
    private volatile Process process;
    private volatile int port;
    private String stage = "credential";
    private volatile String fault = "none";
    private int calls;
    private String key;
    private static String random() { return UUID.randomUUID().toString().replace("-",""); }
    private static String b64(String value) { return Base64.encodeToString(value.getBytes(US_ASCII), Base64.NO_WRAP); }
    private static void check(boolean pass) throws IOException { if (!pass) throw new IOException(); }

    private MobileCode(Context context, String id, String prompt) throws JSONException {
        app=context.getApplicationContext();
        this.id=id;
        this.prompt=prompt;
        snapshot=row("running").toString();
    }
    private JSONObject row(String state) throws JSONException { return new JSONObject().put("id",id).put("state",state); }

    // 轮询不启动进程。保留最后一条回执供本次任务取走，迟到的停止不覆盖已校验的终态。
    static synchronized String invoke(Context context, String raw) {
        try {
            JSONObject req=new JSONObject(raw);
            String id=req.getString("id"), op=req.getString("op");
            if (!UUID.fromString(id).toString().equals(id)) return "{}";
            if ("start".equals(op)) {
                String prompt=req.getString("prompt");
                if (prompt.isEmpty() || prompt.getBytes(UTF_8).length>28000 || prompt.indexOf(0)>=0
                    || current!=null && (!current.finished || current.id.equals(id))) return "{}";
                MobileCode task=new MobileCode(context,id,prompt);
                current=task;
                new Thread(task,"gg-opencode").start();
                return task.row("accepted").toString();
            }
            if (current==null || !current.id.equals(id)) return "{}";
            if ("stop".equals(op) && !current.finished) {
                current.cancel=true;
                current.kill();
            }
            // 先读终态标记，避免读到旧快照后恰好完成而丢失最终结果。
            boolean done=current.finished;
            String state=current.snapshot;
            if(done) current=null;
            return state;
        } catch (Exception ignored) { return "{}"; }
    }

    private void kill() {
        Process p=process;
        if (p!=null && p.isAlive()) p.destroyForcibly();
        ready.countDown();
    }
    private void ensureActive() throws IOException {
        check(!cancel && !bad && SystemClock.elapsedRealtime()<deadline);
    }

    // 日志只在内存中识别监听端口和重试信号。不得向 logcat 写入原始进程输出。
    private void drain(InputStream stream) {
        try (BufferedReader input=new BufferedReader(new InputStreamReader(stream, UTF_8))) {
            String s;
            int total=0;
            while ((s=input.readLine())!=null) {
                check(s.length()<=65536 && (total+=s.length())<4194304);
                String low=s.toLowerCase(Locale.ROOT);
                if (low.contains("llm runtime selected")) {
                    synchronized(this) { check(++calls==1); }
                }
                if (low.contains("stream error") || low.contains("type=retry") || low.contains("retrying")) {
                    fault=providerFault(low);
                    throw new IOException();
                }
                Matcher m=LISTEN.matcher(s);
                if (port==0 && m.find()) {
                    port=Integer.parseInt(m.group(1));
                    ready.countDown();
                }
            }
        } catch (Exception ignored) { if(!finished){bad=true;kill();} }
    }

    // 只保留已知类别。不要记录服务端正文，也不要把请求号中的数字当作 HTTP 状态。
    static String providerFault(String line) {
        if (line.contains("certificate")) return "tls";
        if (line.contains("dns") || line.contains("getaddrinfo")) return "dns";
        if (line.contains("timed out") || line.contains("timeout")) return "timeout";
        if (line.contains("econnreset") || line.contains("socket connection was closed")) return "connection";
        if (line.contains("unauthorized") || line.contains("invalid api key") || line.contains("令牌已过期")
                || line.contains("令牌无效") || line.contains("身份验证失败")) return "auth";
        if (line.contains("quota") || line.contains("额度") || line.contains("余额不足")
                || line.contains("套餐已")) return "quota";
        if (line.contains("rate limit") || line.contains("too many requests")
                || line.contains("请求过于频繁") || line.contains("并发")) return "rate";
        if (line.contains("model not found") || line.contains("模型不存在")) return "model";
        Matcher m=HTTP_STATUS.matcher(line);
        if (!m.find()) return "provider";
        return switch(m.group(1)) {
            case "401" -> "auth";
            case "429" -> "rate";
            case "403" -> "denied";
            case "404" -> "not-found";
            case "400", "422" -> "bad-request";
            default -> "upstream";
        };
    }
    private static final Pattern HTTP_STATUS=Pattern.compile(
        "(?:status(?:code)?|http(?:/1[.]1|/2)?)[^a-z0-9]{1,8}(400|401|403|404|422|429|5[0-9]{2})(?![0-9])");

    private void launch(File root, String proxy) throws Exception {
        File libs=new File(app.getApplicationInfo().nativeLibraryDir);
        File musl=new File(libs,"libgg_musl.so"), cli=new File(libs,"libgg_oc.so");
        check(musl.canExecute() && cli.canExecute());
        // Android 只安装 lib*.so。SONAME 别名留在本次私有目录，目标始终为只读 APK 原件。
        Os.symlink(new File(libs,"libgg_libgcc.so").getAbsolutePath(),new File(root,"libgcc_s.so.1").getAbsolutePath());
        Os.symlink(new File(libs,"libgg_libstdcpp.so").getAbsolutePath(),new File(root,"libstdc++.so.6").getAbsolutePath());
        File work=new File(root,"work");
        check(work.mkdir());
        ProcessBuilder pb=new ProcessBuilder(musl.getPath(),"--library-path",root.getPath(),cli.getPath(),
                "--pure","--print-logs","--log-level","INFO","serve","--hostname","127.0.0.1","--port","0");
        pb.directory(work);
        Map<String,String> e=pb.environment();
        e.clear();
        e.put("PATH","/system/bin");
        e.put("NO_COLOR","1"); e.put("TERM","dumb"); e.put("DO_NOT_TRACK","1");
        e.put("GIT_CONFIG_NOSYSTEM","1"); e.put("GIT_CONFIG_GLOBAL","/dev/null"); e.put("GIT_TERMINAL_PROMPT","0");
        e.put("BUN_CONFIG_NO_INSTALL","1");
        for(String name:new String[]{"HOME","TMPDIR","XDG_CACHE_HOME","XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_STATE_HOME","XDG_RUNTIME_DIR"}){
            File d=new File(root,name); check(d.mkdir()); e.put(name,d.getPath());
        }
        for(String name:new String[]{"AUTOUPDATE","AUTOCOMPACT","PRUNE","MODELS_FETCH","PROJECT_CONFIG","DEFAULT_PLUGINS",
            "EXTERNAL_SKILLS","CLAUDE_CODE","LSP_DOWNLOAD","FFF"}) e.put("OPENCODE_DISABLE_"+name,"1");
        e.put("OPENCODE_EXPERIMENTAL_DISABLE_FILEWATCHER","1");
        e.put("OPENCODE_EXPERIMENTAL_NATIVE_LLM","0");
        e.put("OPENCODE_EXPERIMENTAL_BACKGROUND_SUBAGENTS","0");
        e.put("OPENCODE_EXPERIMENTAL_OUTPUT_TOKEN_MAX","512");
        e.put("OPENCODE_PURE","1"); e.put("OPENCODE_AUTO_SHARE","0");
        e.put("OPENCODE_SERVER_USERNAME",user);
        e.put("OPENCODE_SERVER_PASSWORD",password);
        e.put("HTTPS_PROXY",proxy); e.put("https_proxy",proxy);
        e.put("NO_PROXY","127.0.0.1,localhost");
        try(InputStream cfg=app.getResources().openRawResource(R.raw.gg_mobile_opencode)) {
            String config = new String(read(cfg,16384),UTF_8);
            JSONObject plan = new JSONObject(config);
            JSONObject provider = plan.getJSONObject("provider").getJSONObject(PROVIDER);
            JSONArray allowed = provider.getJSONArray("whitelist");
            JSONArray enabled = plan.getJSONArray("enabled_providers");
            JSONArray keys = provider.getJSONArray("env");
            JSONObject options = provider.getJSONObject("options");
            JSONObject models = provider.getJSONObject("models");
            JSONObject model = models.getJSONObject(MODEL);
            // 交付给子进程前再核对 APK 内的配置，密钥只能经本轮专用环境传入。
            check((PROVIDER + "/" + MODEL).equals(plan.getString("model"))
                && plan.getJSONObject("provider").length()==1
                && enabled.length()==1 && PROVIDER.equals(enabled.getString(0))
                && keys.length()==1 && KEY_ENV.equals(keys.getString(0))
                && "@ai-sdk/openai-compatible".equals(provider.getString("npm"))
                && BASE.equals(options.getString("baseURL")) && !options.has("apiKey")
                && options.getBoolean("includeUsage")
                && allowed.length()==1 && MODEL.equals(allowed.getString(0))
                && models.length()==1 && MODEL.equals(model.getString("id"))
                && model.getJSONObject("limit").getInt("output")==512
                && "disabled".equals(model.getJSONObject("options").getJSONObject("thinking").getString("type")));
            e.put("OPENCODE_CONFIG_CONTENT",config);
        }
        ensureActive();
        e.put(KEY_ENV,key);
        try { process=pb.start(); } finally { e.clear(); }
        process.getOutputStream().close();
        new Thread(()->drain(process.getInputStream()),"gg-oc-stdout").start();
        new Thread(()->drain(process.getErrorStream()),"gg-oc-stderr").start();
        for(int i=0; i<150 && !ready.await(100,TimeUnit.MILLISECONDS);i++) {
            check(process.isAlive()); ensureActive();
        }
        check(port>0 && port<=65535 && process.isAlive());
    }

    private static byte[] read(InputStream in,int cap) throws IOException {
        ByteArrayOutputStream out=new ByteArrayOutputStream();
        byte[] b=new byte[4096];
        for (int n;(n=in.read(b))!=-1;) {check(out.size()+n<=cap);out.write(b,0,n);}
        return out.toByteArray();
    }
    private HttpURLConnection request(String path, JSONObject body,int expected) throws Exception {
        ensureActive();
        check(process.isAlive());
        HttpURLConnection c=(HttpURLConnection)new URL("http://127.0.0.1:"+port+path).openConnection(Proxy.NO_PROXY);
        c.setConnectTimeout(3000);
        c.setReadTimeout(body==null?85000:6000);
        c.setUseCaches(false);
        c.setInstanceFollowRedirects(false);
        c.setRequestProperty("Authorization",auth);
        c.setRequestProperty("Connection","close");
        c.setRequestProperty("Accept",body==null?"text/event-stream":"application/json");
        try {
            if(body!=null){
                byte[] bytes=body.toString().getBytes(UTF_8);
                c.setRequestMethod("POST"); c.setDoOutput(true);
                c.setRequestProperty("Content-Type","application/json"); c.setFixedLengthStreamingMode(bytes.length);
                try(OutputStream out=c.getOutputStream()){out.write(bytes);}
            }
            check(c.getResponseCode()==expected);
            return c;
        } catch(Exception ex){ c.disconnect();throw ex; }
    }

    // 只认本轮 session 内同一父消息的单步回复；推理、工具及服务日志一律不显示。
    private JSONObject consume(BufferedReader in, String session) throws Exception {
        String requester=null, response=null, textId=null, raw=null;
        StringBuilder body=new StringBuilder();
        int total=0, deltas=0;
        boolean begun=false;
        // 仅记录本地枚举的失败阶段。不要把消息、密钥、请求号、模型返回的错误或工具参数写入日志。
        while(true){
            ensureActive();
            stage="events";
            String line=in.readLine();
            check(line!=null && line.length()<=524288 && (total+=line.length())<=12582912);
            if(!line.startsWith("data:")) continue;
            JSONObject e=new JSONObject(line.substring(5).trim());
            String type=e.getString("type");
            JSONObject p=e.optJSONObject("properties");
            if(p==null) continue;
            if(type.equals("session.error")|| type.equals("permission.asked")||type.equals("question.asked")
                    ||type.equals("session.compacted") || type.equals("session.status") &&
                    p.optJSONObject("status")!=null && "retry".equals(p.getJSONObject("status").optString("type"))){
                fault="session";throw new IOException();
            }
            if(type.equals("message.updated")){
                stage="identity";
                JSONObject info=p.getJSONObject("info");
                if(!session.equals(info.optString("sessionID")))continue;
                String msg=info.getString("id");
                check(msg.matches("msg_[A-Za-z0-9_-]{1,240}"));
                if("user".equals(info.optString("role"))){
                    check(requester==null||requester.equals(msg));requester=msg;
                }else if("assistant".equals(info.optString("role"))){
                    check(requester!=null && requester.equals(info.optString("parentID")) && info.isNull("error") &&
                        MODEL.equals(info.optString("modelID")) && PROVIDER.equals(info.optString("providerID"))
                        && (response==null||response.equals(msg)));response=msg;
                }
            }else if(type.equals("message.part.delta") && textId!=null && textId.equals(p.optString("partID"))){
                stage="delta";
                check(raw==null && session.equals(p.getString("sessionID")) && response.equals(p.getString("messageID"))
                        && "text".equals(p.getString("field")));
                body.append(p.getString("delta"));deltas++;
                check(body.length()<=16384);
                String partial=body.toString();
                if(!partial.contains(key) && !partial.contains(password))
                    snapshot=row("streaming").put("text",partial).toString();
            }else if(type.equals("message.part.updated")){
                JSONObject part=p.getJSONObject("part");
                if(response==null || !session.equals(part.optString("sessionID")) || !response.equals(part.optString("messageID")))continue;
                String pid=part.getString("id");
                stage="part";
                switch(part.getString("type")){
                    case "snapshot": case "patch": case "reasoning": break;
                    case "step-start": check(!begun);begun=true;break;
                    case "text":
                        stage="text";
                        check(begun && raw==null && (textId==null||textId.equals(pid)) && !part.optBoolean("ignored") && !part.optBoolean("synthetic"));
                        textId=pid;
                        if(part.optJSONObject("time")!=null && part.getJSONObject("time").optLong("end")>0){
                            stage="assembled";
                            raw=part.getString("text");
                            check(!raw.trim().isEmpty() && raw.getBytes(UTF_8).length<=16384 && !raw.contains(key) &&
                                !raw.contains(password) && (deltas==0||body.toString().trim().equals(raw.trim())));
                        }
                        break;
                    case "step-finish":
                        stage="finish";
                        String reason=part.optString("reason");
                        if(!"stop".equals(reason)){
                            // 达到输出上限仍是未完成的回合，绝不将半截方案交付给工程。
                            fault="length".equals(reason) ? "output-limit" : "unfinished";
                            throw new IOException();
                        }
                        check(raw!=null);
                        stage="usage";
                        JSONObject t=part.getJSONObject("tokens"), cache=t.getJSONObject("cache");
                        long a=amount(t,"input")+amount(cache,"read")+amount(cache,"write");
                        long b=amount(t,"output"), r=t.has("reasoning")?amount(t,"reasoning"):0;
                        if(r>0) {
                            long sum=amount(t,"total");
                            if(sum==a+b+r)b+=r;
                            else check(sum==a+b && b>=r);
                        }
                        stage="budget";
                        check(a>0 && a<=32768 && b>0 && b<=512);
                        stage="accounting";
                        check(!t.has("total")||amount(t,"total")==a+b);
                        Log.i(TAG,"official-cli android-arm64 completed model="+MODEL+" deltas="+deltas+" input="+a+" output="+b);
                        return row("succeeded").put("providerId",response).put("inputTokens",a)
                                .put("outputTokens",b).put("proposalJson",raw);
                    default: throw new IOException();
                }
            }
        }
    }
    private static long amount(JSONObject o,String k)throws Exception{
        Object v=o.get(k);check(v instanceof Integer || v instanceof Long);
        long n=((Number)v).longValue();check(n>=0 && n<=65536);return n;
    }
    private JSONObject execute() throws Exception {
        stage="subscribe";
        HttpURLConnection events=request("/event",null,200);
        try (BufferedReader in=new BufferedReader(new InputStreamReader(events.getInputStream(),UTF_8))) {
            check(events.getContentType().startsWith("text/event-stream"));
            stage="session";
            HttpURLConnection session=request("/session",new JSONObject().put("title","GameGen single game programming task"),200);
            String sid;
            try(InputStream s=session.getInputStream()){
                sid=new JSONObject(new String(read(s,65536),UTF_8)).getString("id");
            }finally{session.disconnect();}
            check(sid.matches("ses_[A-Za-z0-9_-]{1,240}"));
            JSONObject task=new JSONObject().put("agent","build").put("tools",new JSONObject())
                .put("model",new JSONObject().put("providerID",PROVIDER).put("modelID",MODEL))
                .put("parts",new JSONArray().put(new JSONObject().put("type","text").put("text",prompt)));
            stage="submit"; ensureActive(); submitted=true;
            request("/session/"+sid+"/prompt_async",task,204).disconnect();
            stage="events";
            return consume(in,sid);
        } finally { events.disconnect(); }
    }

    private static void clean(File file) throws IOException {
        // 每次仅清除本进程创建的目录。不跟随 APK 链接，不能删除安装文件。
        if (Files.isDirectory(file.toPath(),LinkOption.NOFOLLOW_LINKS)) {
            File[] files=file.listFiles();
            if(files!=null) for(File child:files)clean(child);
        }
        Files.deleteIfExists(file.toPath());
    }
    @Override public void run() {
        File work=null;
        ScheduledExecutorService timer=Executors.newSingleThreadScheduledExecutor();
        timer.schedule(this::kill,86,TimeUnit.SECONDS);
        try (MobileCodeNetwork network=new MobileCodeNetwork()) {
            byte[] raw=MobileCodeSecret.load(app);
            check(raw!=null);
            try { key=new String(raw,US_ASCII); } finally { Arrays.fill(raw,(byte)0); }
            check(!prompt.contains(key));
            // 只收拾上一次非正常退出留下的本应用专用目录；此时保证没有另一轮在运行。
            File base=new File(app.getCacheDir(),"gamegen-mobile-code");
            check(base.isDirectory() || base.mkdir());
            File[] stale=base.listFiles();
            if(stale!=null) for(File dir:stale) if(dir.getName().matches("gg-opencode-[0-9]+"))clean(dir);
            stage="launch";
            work=Files.createTempDirectory(base.toPath(),"gg-opencode-").toFile();
            launch(work,network.proxy());
            Log.i(TAG,"official-cli android-arm64 ready");
            snapshot=execute().toString();
        } catch(Exception ex) {
            Log.w(TAG,"android-cli stage="+stage+" state="+(cancel?"stopped":fault)+" type="+ex.getClass().getSimpleName());
            try {snapshot=row(cancel?"stopped":submitted?"unknown":"failed").toString();}
            catch(JSONException unused){snapshot="{}";}
        }finally{
            key=null;
            prompt=null;
            timer.shutdownNow();
            kill();
            try {
                if(process!=null)process.waitFor(2,TimeUnit.SECONDS);
                if(work!=null && (process==null||!process.isAlive()))clean(work);
            } catch(Exception ignored){ Log.w(TAG,"temporary cleanup pending"); }
            finished=true;
        }
    }
}
