package com.aimeta.gamegen.opencode;

import android.os.Binder;
import android.os.IBinder;
import android.os.ParcelFileDescriptor;
import android.os.RemoteException;

import com.aimeta.gamegen.opencode.turn.v1.IOpenCodeModelBroker;
import com.aimeta.gamegen.opencode.turn.v1.IOpenCodeTurnSession;
import com.aimeta.gamegen.opencode.turn.v1.OpenCodeModelReply;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.FutureTask;
import java.util.concurrent.SynchronousQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.concurrent.atomic.AtomicBoolean;

/** 同一隔离服务的轮次通道。每次短调用最多一张票，网络等待不占用镜像或 Binder。 */
final class OfflineTurnControl extends IOpenCodeTurnSession.Stub {
    private static final String PROTOCOL = "gg-android-opencode-turn/1";
    private static final String INVALID = "OPENCODE_IPC_INVALID_REQUEST";
    private static final String MISMATCH = "OPENCODE_IPC_IDENTITY_MISMATCH";
    private static final String STALE = "OPENCODE_IPC_STALE_EPOCH";
    private static final String UNAVAILABLE = "OPENCODE_IPC_UNAVAILABLE";
    private static final String TIMEOUT = "OPENCODE_IPC_TIMEOUT";
    private static final String UUID4 = "[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}";
    private static final String HASH = "sha256:[0-9a-f]{64}";
    private final OfflineStoreControl store;
    private final ThreadPoolExecutor calls = new ThreadPoolExecutor(0, 1, 30, TimeUnit.SECONDS,
            new SynchronousQueue<>(), action -> new Thread(action, "GameGenTurnControl"));
    private final AtomicBoolean occupied = new AtomicBoolean();

    OfflineTurnControl(OfflineStoreControl store) { this.store = store; }
    void close() { calls.shutdownNow(); }

    @Override public byte[] startTurn(byte[] raw, IOpenCodeModelBroker broker) {
        return invoke("startTurn", raw, broker);
    }
    @Override public byte[] readTurn(byte[] raw) { return invoke("readTurn", raw, null); }
    @Override public byte[] stopTurn(byte[] raw) { return invoke("stopTurn", raw, null); }

    private byte[] invoke(String method, byte[] raw, IOpenCodeModelBroker broker) {
        int uid = Binder.getCallingUid();
        long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(15);
        String id = null, epoch = null;
        boolean armed = false;
        try {
            Map<String, Object> envelope = parse(raw, 32768);
            keys(envelope, "protocolVersion", "method", "requestId", "runEpoch", "params");
            require(PROTOCOL.equals(envelope.get("protocolVersion")) && method.equals(envelope.get("method")), INVALID);
            String run = field(envelope, "runEpoch", UUID4);
            String request = field(envelope, "requestId", UUID4);
            String binding = store.turnBinding(uid, run);
            epoch = run;
            id = request;
            Map<String, Object> params = object(envelope.get("params"));
            field(params, "turnId", UUID4);
            field(params, "startRequestId", UUID4);
            field(params, "planHash", HASH);
            if (!occupied.compareAndSet(false, true)) throw new IOException("OPENCODE_IPC_BUSY");
            armed = true;
            Call call = new Call(uid, run, binding, request, deadline, params);
            FutureTask<byte[]> task = new FutureTask<>(() -> {
                try {
                    Object data = "startTurn".equals(method) ? call.start(broker) : call.inspect(method);
                    call.check();
                    return encode(map("protocolVersion", PROTOCOL, "requestId", request,
                            "runEpoch", run, "method", method, "ok", true, "data", data));
                } catch (IOException e) {
                    return failure(method, request, run, e.getMessage(), call.mutating);
                }
            });
            calls.execute(task);
            try {
                return task.get(Math.max(0, deadline - System.nanoTime()), TimeUnit.NANOSECONDS);
            } catch (TimeoutException e) {
                task.cancel(true);
                return failure(method, request, run, TIMEOUT, true);
            } catch (InterruptedException e) {
                task.cancel(true);
                Thread.currentThread().interrupt();
                return failure(method, request, run, UNAVAILABLE, true);
            }
        } catch (IOException e) {
            return failure(method, id, epoch, e.getMessage(), false);
        } catch (Exception e) {
            return failure(method, id, epoch, UNAVAILABLE, armed);
        } finally {
            if (armed) occupied.set(false);
        }
    }

    private final class Call {
        final int uid;
        final String epoch, binding, id;
        final long deadline;
        final Map<String, Object> params;
        final AtomicBoolean dead = new AtomicBoolean();
        boolean mutating;

        Call(int uid, String epoch, String binding, String id, long deadline, Map<String, Object> params) {
            this.uid = uid; this.epoch = epoch; this.binding = binding; this.id = id;
            this.deadline = deadline; this.params = params;
        }

        void check() throws IOException {
            require(!dead.get() && !Thread.currentThread().isInterrupted(), STALE);
            require(System.nanoTime() < deadline, TIMEOUT);
            store.requireTurnScope(uid, epoch, binding, null);
        }

        Map<String, Object> identity() {
            return map("turnId", params.get("turnId"), "startRequestId", params.get("startRequestId"),
                    "planHash", params.get("planHash"));
        }

        Map<String, Object> start(IOpenCodeModelBroker broker) throws IOException, RemoteException {
            keys(params, "turnId","startRequestId","planHash","planId","upstreamSessionId",
                    "userMessageId","userText","modelCallId","inputHash","grantHash");
            require(id.equals(params.get("startRequestId")) && broker != null, INVALID);
            field(params, "planId", UUID4);
            field(params, "modelCallId", UUID4);
            field(params, "grantHash", HASH);
            field(params, "inputHash", HASH);
            field(params, "userMessageId", "msg[A-Za-z0-9_-]{1,125}");
            String upstream = field(params, "upstreamSessionId", "ses[A-Za-z0-9_-]{1,125}");
            require(params.get("userText") instanceof String text && !text.isEmpty()
                    && text.getBytes(StandardCharsets.UTF_8).length <= 8192, INVALID);
            store.requireTurnScope(uid, epoch, binding, upstream);
            IBinder peer = broker.asBinder();
            require(peer != null && !(peer instanceof Binder) && peer.isBinderAlive(), MISMATCH);
            IBinder.DeathRecipient death = () -> dead.set(true);
            peer.linkToDeath(death, 0);
            try {
                Map<String,Object> key = identity();
                key.put("modelCallId", params.get("modelCallId"));
                key.put("inputHash", params.get("inputHash"));
                // 重连只消费已持久结果。读回调不会产生模型调用、授权或写票。
                String readId = UUID.randomUUID().toString();
                check();
                OpenCodeModelReply response = broker.readModel(modelRequest("readModel", readId, key));
                require(response != null, UNAVAILABLE);
                try (ParcelFileDescriptor fd = response.responseBody) {
                    Map<String,Object> data = brokerData(response.envelope, "readModel", readId);
                    keys(data, "model","page");
                    Map<String,Object> model = object(data.get("model"));
                    String state = phase(model, key);
                    Map<String,Object> page = object(data.get("page"));
                    if ("succeeded".equals(state)) {
                        byte[] suffix = resultBytes(page, fd, field(model, "resultHash", HASH), deadline);
                        Map<String,Object> result = identity();
                        result.put("resultHash", model.get("resultHash"));
                        result.put("resultBytes", suffix.length);
                        check();
                        mutating = true;
                        Map<String,Object> written = store.turn(uid, epoch, binding, id,
                                "persistTurnResult", result, suffix, deadline);
                        Map<String,Object> marker = verifyWritten(written, key);
                        require(model.get("resultHash").equals(marker.get("resultHash")), MISMATCH);
                        return summary("succeeded", marker);
                    }
                    require(fd == null && page.equals(map("mode","none")), INVALID);
                    require("queued".equals(state), "OPENCODE_IPC_CONFLICT");
                }
                Map<String,Object> fields = new LinkedHashMap<>(params);
                fields.remove("planId");
                fields.put("startParamsHash", OfflineWorkerSession.digest(encode(params)));
                check();
                mutating = true;
                Map<String,Object> written = store.turn(uid, epoch, binding, id,
                        "persistTurnStart", fields, null, deadline);
                verifyWritten(written, key);
                Map<String,Object> dispatch = new LinkedHashMap<>(key);
                dispatch.put("userMessageId", params.get("userMessageId"));
                dispatch.put("upstreamSessionId", upstream);
                require(dispatch.equals(written.get("modelDispatch")), MISMATCH);
                // 同一轮用户消息已由宿主 CAS 发布且复验，写票已释放，才可提交一次。
                check();
                String submitId = UUID.randomUUID().toString();
                byte[] raw = broker.submitModel(modelRequest("submitModel", submitId, key));
                String state = phase(brokerData(raw, "submitModel", submitId), key);
                require("in_flight".equals(state) || "succeeded".equals(state), UNAVAILABLE);
                return summary("queued", null);
            } finally {
                try { peer.unlinkToDeath(death, 0); } catch (java.util.NoSuchElementException ignored) {}
            }
        }

        Map<String,Object> verifyWritten(Map<String,Object> written, Map<String,Object> key) throws IOException {
            require("written".equals(written.get("outcome")), MISMATCH);
            Map<String,Object> receipt = object(written.get("receipt"));
            for (String name : key.keySet()) require(key.get(name).equals(receipt.get(name)), MISMATCH);
            Map<String,Object> marker = object(receipt.get("marker"));
            require(params.get("upstreamSessionId").equals(receipt.get("upstreamSessionId"))
                    && params.get("userMessageId").equals(marker.get("userMessageId")), MISMATCH);
            return marker;
        }

        byte[] modelRequest(String method, String requestId, Map<String,Object> key) {
            return encode(map("protocolVersion", PROTOCOL,"method",method,"requestId",requestId,
                    "runEpoch",epoch,"params",key));
        }

        Map<String,Object> brokerData(byte[] raw, String method, String requestId) throws IOException {
            check();
            Map<String,Object> value = parse(raw, 32768);
            keys(value, "protocolVersion","method","requestId","runEpoch","ok","data");
            require(PROTOCOL.equals(value.get("protocolVersion")) && method.equals(value.get("method"))
                    && requestId.equals(value.get("requestId")) && epoch.equals(value.get("runEpoch"))
                    && Boolean.TRUE.equals(value.get("ok")), MISMATCH);
            return object(value.get("data"));
        }

        // readTurn 永远只拿只读票。停止的授权撤销由宿主账本先提交，隔离进程不推断供应商收费状态。
        Map<String,Object> inspect(String method) throws IOException {
            boolean stop = "stopTurn".equals(method);
            if (stop) keys(params,"turnId","startRequestId","planHash");
            else keys(params,"turnId","startRequestId","planHash","afterSeq","limit");
            long after = stop ? 0 : Long.parseLong(field(params,"afterSeq","0|[1-9][0-9]{0,18}"));
            int limit = stop ? 1 : bounded(params.get("limit"), 64);
            check();
            Map<String,Object> data = store.turn(uid, epoch, binding, id, "inspectTurn", identity(), null, deadline);
            Map<String,Object> start = object(data.get("start"));
            for (String name : identity().keySet()) require(params.get(name).equals(start.get(name)), MISMATCH);
            Map<String,Object> complete = data.get("completion") == null ? null : object(data.get("completion"));
            if (complete != null) {
                for (String name : Arrays.asList("turnId","startRequestId","planHash","modelCallId","inputHash","upstreamSessionId")) {
                    require(start.get(name).equals(complete.get(name)), MISMATCH);
                }
                require(object(start.get("marker")).get("userMessageId")
                        .equals(object(complete.get("marker")).get("userMessageId")), MISMATCH);
            }
            String phase = complete != null ? "succeeded" : stop ? "cancel_requested" : "queued";
            Map<String,Object> summary = summary(phase, complete == null ? null : object(complete.get("marker")));
            if (stop) return summary;
            long last = Long.parseLong((String) summary.get("lastEventSeq"));
            require(after <= last, INVALID);
            List<Object> events = new ArrayList<>();
            long next = after;
            while (next < last && events.size() < limit) {
                next++;
                events.add(map("seq",Long.toString(next),"phase", next == 1 ? "queued" : "succeeded"));
            }
            return map("turn",summary,"events",events,"nextSeq",Long.toString(next),"hasMore",next < last);
        }

        Map<String,Object> summary(String phase, Map<String,Object> marker) {
            Map<String,Object> data = identity();
            data.put("phase", phase);
            data.put("lastEventSeq", marker == null ? "1" : "2");
            data.put("assistantMessageId", marker == null ? null : marker.get("assistantMessageId"));
            data.put("resultHash", marker == null ? null : marker.get("resultHash"));
            return data;
        }
    }

    private static String phase(Map<String,Object> model, Map<String,Object> key) throws IOException {
        keys(model,"turnId","startRequestId","planHash","modelCallId","inputHash","phase","resultHash");
        for (String name : key.keySet()) require(key.get(name).equals(model.get(name)), MISMATCH);
        String phase = field(model,"phase","queued|in_flight|succeeded|failed|cancelled|needs_confirmation");
        require("succeeded".equals(phase) == (model.get("resultHash") != null), MISMATCH);
        return phase;
    }

    private static byte[] resultBytes(Map<String,Object> page, ParcelFileDescriptor fd, String hash,
                                      long deadline) throws IOException {
        byte[] raw;
        boolean inline = "inline".equals(page.get("mode"));
        if (inline) {
            keys(page,"mode","result");
            require(fd == null, INVALID);
            raw = encode(page.get("result"));
        } else {
            keys(page,"mode","bytes","sha256");
            require("pipe".equals(page.get("mode")) && hash.equals(page.get("sha256")), MISMATCH);
            raw = OfflineTurnStorePipe.read(fd, bounded(page.get("bytes"), 262144), deadline);
        }
        require(hash.equals(OfflineWorkerSession.digest(raw)), MISMATCH);
        Map<String,Object> result = parse(raw, 262144);
        keys(result,"proposalJson");
        require(result.get("proposalJson") instanceof String text && !text.isEmpty()
                // 码点限制仅适用于内联结果。管道按完整规范 JSON 的 UTF-8 字节预算核验。
                && text.indexOf('\0') < 0 && (!inline || text.codePointCount(0, text.length()) <= 16384)
                && Arrays.equals(raw, encode(result)), INVALID);
        return raw;
    }

    private static Map<String,Object> parse(byte[] raw, int limit) throws IOException {
        require(raw != null && raw.length > 0 && raw.length <= limit, INVALID);
        StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(raw));
        Map<String,Object> value = OfflineWorkerSession.readObject(raw);
        checkText(value);
        return value;
    }

    private static void checkText(Object value) throws IOException {
        if (value instanceof String s) {
            require(s.indexOf('\0') == -1 && StandardCharsets.UTF_8.newEncoder().canEncode(s), INVALID);
        } else if (value instanceof Map<?,?> m) {
            for (Object child : m.values()) checkText(child);
        } else if (value instanceof List<?> seq) {
            for (Object child : seq) checkText(child);
        }
    }

    private static int bounded(Object value, int limit) throws IOException {
        require(value instanceof Long n && n > 0 && n <= limit, INVALID);
        return ((Long)value).intValue();
    }

    private static String field(Map<String,Object> value, String name, String pattern) throws IOException {
        require(value.get(name) instanceof String s && s.matches(pattern), INVALID);
        return (String) value.get(name);
    }

    @SuppressWarnings("unchecked")
    private static Map<String,Object> object(Object value) throws IOException {
        require(value instanceof Map<?,?>, INVALID);
        return (Map<String,Object>) value;
    }

    private static void keys(Map<String,Object> value, String... keys) throws IOException {
        require(value.keySet().equals(new HashSet<>(Arrays.asList(keys))), INVALID);
    }

    private static Map<String,Object> map(Object... values) {
        Map<String,Object> result = new LinkedHashMap<>();
        for (int i = 0; i < values.length; i += 2) result.put((String)values[i], values[i+1]);
        return result;
    }

    private static byte[] encode(Object value) {
        return OfflineWorkerSession.canonical(value).getBytes(StandardCharsets.UTF_8);
    }

    private static void require(boolean ok, String code) throws IOException {
        if (!ok) throw new IOException(code);
    }

    private static byte[] failure(String method, String id, String epoch, String code, boolean unknown) {
        if (code == null || !code.matches("OPENCODE_IPC_(INVALID_REQUEST|IDENTITY_MISMATCH|SCOPE_MISMATCH|STALE_EPOCH|UNAVAILABLE|BUSY|TIMEOUT|CONFLICT|NOT_FOUND|LIMIT)"))
            code = UNAVAILABLE;
        return encode(map("protocolVersion",PROTOCOL,"method",method,"requestId",id,"runEpoch",epoch,"ok",false,
                "error",map("code",code,"outcome",unknown ? "submitted_unknown" : "not_submitted")));
    }
}
