package com.aimeta.gamegen.opencode;

import android.os.ParcelFileDescriptor;
import android.os.RemoteException;

import com.aimeta.gamegen.opencode.store.v1.OpenCodeCheckoutReply;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.UUID;

import static com.aimeta.gamegen.opencode.OfflineWorkerSession.canonical;
import static com.aimeta.gamegen.opencode.OfflineWorkerSession.digest;

/** 一次轮次存储 RPC，一张票。普通通道等待发布时，复验通道只读自己的 FD，不再向宿主领票。 */
final class OfflineTurnStore {
    static final String PROTOCOL = "gg-android-opencode-turn-store/1";
    static final String START = "persistTurnStart";
    static final String RESULT = "persistTurnResult";
    static final String INSPECT = "inspectTurn";
    private static final String INVALID = "OPENCODE_IPC_INVALID_REQUEST";
    private static final String SCOPE = "OPENCODE_IPC_SCOPE_MISMATCH";
    private static final String MISMATCH = "OPENCODE_IPC_IDENTITY_MISMATCH";
    private static final String CONFLICT = "OPENCODE_IPC_CONFLICT";
    private static final String TIMEOUT = "OPENCODE_IPC_TIMEOUT";
    private static final String UNAVAILABLE = "OPENCODE_IPC_UNAVAILABLE";
    private static final String DIGEST = "sha256:[0-9a-f]{64}";
    private static final String MESSAGE = "msg[A-Za-z0-9_-]{1,125}";
    private static final String SESSION = "ses[A-Za-z0-9_-]{1,125}";
    private static final String UUID_V4 = "[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}";
    private static final String[] DISPATCH = {"turnId", "startRequestId", "planHash", "modelCallId",
            "inputHash", "upstreamSessionId", "userMessageId"};

    interface Scope { void check() throws IOException; }

    private final OfflineStoreControl.StoreSession session;
    private final Scope scope;
    private final String epoch;
    private final String bindingHash;
    private final String requestId;
    private final String task;
    private final String requestHash;
    private final Map<String, Object> params;
    private final Map<String, Object> identity;
    final long deadline;
    private Map<String, Object> ticket;
    private Map<String, Object> expectedStart;
    private Map<String, Object> expectedCompletion;
    private Map<String, Object> expectedReceipt;
    private String generation;
    private String imageHash;
    private int imageBytes;
    private String candidateVerifyId;
    // publish 前的 volatile 写使两次独立 Binder 回调都能看见冻结的候选与原始回执。
    private volatile String phase;

    OfflineTurnStore(OfflineStoreControl.StoreSession session, String epoch, String bindingHash,
            String requestId, String task, Map<String, Object> params, long deadline, Scope scope) throws IOException {
        this.session = session;
        this.epoch = epoch;
        this.bindingHash = bindingHash;
        this.requestId = requestId;
        this.task = task;
        this.params = params;
        this.deadline = deadline;
        this.scope = scope;
        identity = fields("turnId", field(params, "turnId", UUID_V4),
                "startRequestId", field(params, "startRequestId", UUID_V4), "planHash", field(params, "planHash", DIGEST));
        require(INSPECT.equals(task) != requestId.equals(identity.get("startRequestId")), SCOPE);
        requestHash = digest(bytes(fields("op", task, "bindingHash", bindingHash, "params", params)));
    }

    /** 已核基础安装可继续使用旧五方法。仅在同代开发回执、迁移及运行组件一致时开放三条新命令。 */
    static void checkWorkerProfile(android.content.Context context, OfflineServiceAssets assets) throws IOException {
        require(android.os.Build.VERSION.SDK_INT >= 28, UNAVAILABLE);
        TurnInstallation.verify(context, assets);
        Map<String, Object> descriptor = object(assets.closure.get("bundleReceipt"));
        long size = count(descriptor, "bytes");
        require(size > 0 && size <= 2 * 1024 * 1024
                && "assets/opencode/bundle-receipt.json".equals(descriptor.get("logicalName")), MISMATCH);
        byte[] raw = new byte[(int) size];
        try (java.io.InputStream stream = context.getAssets().open("opencode/bundle-receipt.json")) {
            int offset = 0;
            while (offset < raw.length) {
                int n = stream.read(raw, offset, raw.length - offset);
                require(n > 0, MISMATCH);
                offset += n;
            }
            require(stream.read() < 0, MISMATCH);
        }
        require(digest(raw).equals(descriptor.get("sha256")), MISMATCH);
        Map<String, Object> receipt = decode(raw, raw.length);
        require("gg-android-opencode-worker-bundle-receipt/1".equals(receipt.get("format"))
                && "development".equals(receipt.get("channel"))
                && "turn-dev".equals(receipt.get("drizzleProfile"))
                && Boolean.FALSE.equals(receipt.get("workerClosureAccepted"))
                && Long.valueOf(0).equals(receipt.get("exitCode"))
                && assets.closure.get("workerBundle").equals(receipt.get("bundle"))
                && assets.closure.get("bootstrap").equals(receipt.get("bootstrap"))
                && assets.closure.get("offlinePackagesReceipt").equals(receipt.get("offlinePackagesReceipt"))
                && assets.closure.get("migrationManifest").equals(receipt.get("migrationManifest"))
                && assets.migrationsHash.equals(receipt.get("migrationsHash")), MISMATCH);
    }

    private void check() throws IOException {
        if (deadline - System.nanoTime() <= 0 || Thread.currentThread().isInterrupted()) throw new IOException(TIMEOUT);
        scope.check();
        require(session.turnGrant == this, SCOPE);
    }

    Map<String, Object> execute(byte[] suffix) throws IOException {
        check();
        checkParams(suffix);
        boolean releasing = false;
        try {
            checkout();
            // 每次都从本次 checkout 的真实 head 读开始标记，不能依靠前一轮缓存认定消息归属。
            Map<String, Object> before = inspect(session.headImage, session.headGeneration, session.headHash,
                    INSPECT.equals(task) ? requestId : freshId());
            if (INSPECT.equals(task)) {
                releasing = true;
                release("read_complete");
                return before;
            }
            expectedStart = before.get("start") == null ? null : object(before.get("start"));
            expectedCompletion = before.get("completion") == null ? null : object(before.get("completion"));
            if (RESULT.equals(task)) require(expectedStart != null, CONFLICT);
            if (START.equals(task) && expectedStart != null) checkStart(expectedStart);
            check();
            OfflineWorkerSession.WorkerReply reply = START.equals(task)
                    ? session.worker.call(task, requestId, bindingHash, session.stableBinding,
                            session.headGeneration, session.headHash, params, session.headImage, deadline)
                    : session.worker.callTurnResult(requestId, bindingHash, session.stableBinding,
                            session.headGeneration, session.headHash, params, session.headImage, suffix,
                            (String) params.get("resultHash"), deadline);
            boolean written = validateWrite(reply);
            if (written) publish(reply.body);
            // existing 只能和原来已提交的映像对账，弃还未使用的写票，绝不重新发布或派发。
            releasing = true;
            release(written ? "finish" : "abandon");
            return reply.data;
        } catch (RemoteException error) {
            throw new IOException(UNAVAILABLE, error);
        } finally {
            if (ticket != null && !releasing) {
                try { release("abandon"); }
                catch (IOException | RemoteException | RuntimeException ignored) {
                    // 保留原故障。已发生的 CAS 只能由宿主按原号核查，不能声称已回滚。
                }
            }
        }
    }

    private void checkParams(byte[] suffix) throws IOException {
        if (START.equals(task)) {
            keys(params, "dbBinding", "turnId", "startRequestId", "planHash", "localSessionId", "upstreamSessionId",
                    "userMessageId", "userText", "modelCallId", "inputHash", "grantHash", "startParamsHash");
            field(params, "localSessionId", UUID_V4);
            field(params, "upstreamSessionId", SESSION);
            field(params, "userMessageId", MESSAGE);
            field(params, "modelCallId", UUID_V4);
            for (String name : new String[]{"inputHash", "grantHash", "startParamsHash"}) field(params, name, DIGEST);
            require(suffix == null && params.get("userText") instanceof String text && !text.isEmpty()
                    && text.indexOf(0) < 0 && StandardCharsets.UTF_8.newEncoder().canEncode(text)
                    && text.getBytes(StandardCharsets.UTF_8).length <= 8192, INVALID);
        } else if (RESULT.equals(task)) {
            keys(params, "dbBinding", "turnId", "startRequestId", "planHash", "resultHash", "resultBytes");
            require(suffix != null && suffix.length > 0 && suffix.length <= 262144
                    && count(params, "resultBytes") == suffix.length
                    && digest(suffix).equals(params.get("resultHash")), INVALID);
            Map<String, Object> document = decode(suffix, 262144);
            keys(document, "proposalJson");
            require(document.get("proposalJson") instanceof String json && !json.isEmpty()
                    && json.indexOf(0) < 0 && StandardCharsets.UTF_8.newEncoder().canEncode(json)
                    && Arrays.equals(bytes(document), suffix), INVALID);
        } else {
            require(INSPECT.equals(task) && suffix == null, INVALID);
            keys(params, "dbBinding", "turnId", "startRequestId", "planHash");
        }
    }

    private void checkout() throws IOException, RemoteException {
        Map<String, Object> lease = new LinkedHashMap<>(identity);
        lease.put("task", task);
        lease.put("mode", INSPECT.equals(task) ? "read" : "write");
        lease.put("requestHash", requestHash);
        OpenCodeCheckoutReply reply = session.callback.checkout(request("checkout", lease));
        require(reply != null, UNAVAILABLE);
        try (ParcelFileDescriptor image = reply.image) {
            Map<String, Object> data = response("checkout", reply.envelope);
            keys(data, "ticket", "generation", "sha256", "bytes", "migrationsHash", "workerRequestHash");
            Map<String, Object> fresh = object(data.get("ticket"));
            keys(fresh, "leaseId", "requestHash");
            field(fresh, "leaseId", UUID_V4);
            require(requestHash.equals(fresh.get("requestHash")) && requestHash.equals(data.get("workerRequestHash")), SCOPE);
            ticket = fresh;
            require(session.assets.migrationsHash.equals(data.get("migrationsHash")), MISMATCH);
            String base = field(data, "generation", "[1-9][0-9]{0,18}");
            String hash = field(data, "sha256", DIGEST);
            long length = count(data, "bytes");
            require(length >= 512 && length <= 8388608, INVALID);
            long next = counter(base);
            long current = counter(session.headGeneration);
            require(next > current || (next == current && hash.equals(session.headHash)), CONFLICT);
            require(INSPECT.equals(task) || next < Long.MAX_VALUE, CONFLICT);
            byte[] raw = OfflineTurnStorePipe.read(image, (int) length, deadline);
            require(hash.equals(digest(raw)), MISMATCH);
            check();
            session.updateHead(base, hash, raw);
        }
    }

    private Map<String, Object> inspect(byte[] image, String generation, String hash, String id) throws IOException {
        check();
        Map<String, Object> query = new LinkedHashMap<>(identity);
        query.put("dbBinding", session.dbBinding);
        OfflineWorkerSession.WorkerReply reply = session.worker.call(INSPECT, id, bindingHash, session.stableBinding,
                generation, hash, query, image, deadline);
        require(reply.body.length == 0, MISMATCH);
        keys(reply.data, "start", "completion");
        if (reply.data.get("start") == null) {
            require(reply.data.get("completion") == null, CONFLICT);
        } else {
            Map<String, Object> start = stage(reply.data.get("start"), false);
            if (reply.data.get("completion") != null) {
                Map<String, Object> completion = stage(reply.data.get("completion"), true);
                require(dispatch(start).equals(dispatch(completion)), SCOPE);
            }
        }
        return reply.data;
    }

    private Map<String, Object> stage(Object raw, boolean completed) throws IOException {
        Map<String, Object> value = object(raw);
        keys(value, "turnId", "startRequestId", "planHash", "modelCallId", "inputHash", "requestHash",
                "upstreamSessionId", "marker");
        require(value.entrySet().containsAll(identity.entrySet()), SCOPE);
        field(value, "modelCallId", UUID_V4);
        field(value, "inputHash", DIGEST);
        field(value, "requestHash", DIGEST);
        String upstream = field(value, "upstreamSessionId", SESSION);
        require(session.localSessions.containsKey(upstream), SCOPE);
        Map<String, Object> marker = object(value.get("marker"));
        keys(marker, "userMessageId", "assistantMessageId", "resultHash", "state");
        String user = field(marker, "userMessageId", MESSAGE);
        if (completed) {
            require("completed".equals(marker.get("state"))
                    && !user.equals(field(marker, "assistantMessageId", MESSAGE)), MISMATCH);
            field(marker, "resultHash", DIGEST);
        } else {
            require("started".equals(marker.get("state")) && marker.get("assistantMessageId") == null
                    && marker.get("resultHash") == null, MISMATCH);
        }
        return value;
    }

    private static Map<String, Object> dispatch(Map<String, Object> receipt) throws IOException {
        Map<String, Object> result = new LinkedHashMap<>();
        for (String name : DISPATCH) result.put(name, receipt.get(name));
        result.put("userMessageId", object(receipt.get("marker")).get("userMessageId"));
        return result;
    }

    private void checkStart(Map<String, Object> receipt) throws IOException {
        Map<String, Object> fromParams = new LinkedHashMap<>();
        for (String key : DISPATCH) fromParams.put(key, params.get(key));
        require(fromParams.equals(dispatch(receipt)) && requestHash.equals(receipt.get("requestHash")), SCOPE);
    }

    private boolean validateWrite(OfflineWorkerSession.WorkerReply reply) throws IOException {
        boolean start = START.equals(task);
        Map<String, Object> data = reply.data;
        if (start) keys(data, "outcome", "receipt", "modelDispatch");
        else keys(data, "outcome", "receipt");
        boolean written = "written".equals(data.get("outcome"));
        require(written || "existing".equals(data.get("outcome")), MISMATCH);
        expectedReceipt = stage(data.get("receipt"), !start);
        require(requestHash.equals(expectedReceipt.get("requestHash")), SCOPE);
        if (start) {
            checkStart(expectedReceipt);
            require(written ? dispatch(expectedReceipt).equals(data.get("modelDispatch"))
                    : data.get("modelDispatch") == null, MISMATCH);
        } else {
            require(dispatch(expectedStart).equals(dispatch(expectedReceipt))
                    && params.get("resultHash").equals(object(expectedReceipt.get("marker")).get("resultHash")), SCOPE);
        }
        Map<String, Object> prior = start ? expectedStart : expectedCompletion;
        if (!written) {
            require(reply.body.length == 0 && expectedReceipt.equals(prior), CONFLICT);
        } else {
            require(prior == null && reply.body.length >= 512 && reply.body.length <= 8388608, CONFLICT);
            if (start) expectedStart = expectedReceipt;
            else expectedCompletion = expectedReceipt;
        }
        return written;
    }

    private void publish(byte[] image) throws IOException, RemoteException {
        check();
        generation = Long.toString(counter(session.headGeneration) + 1);
        imageHash = digest(image);
        imageBytes = image.length;
        Map<String, Object> fields = fields("task", task, "ticket", ticket, "candidateHash", imageHash,
                "candidateBytes", imageBytes, "baseGeneration", session.headGeneration,
                "baseImageHash", session.headHash, "migrationsHash", session.assets.migrationsHash,
                "turnReceipt", expectedReceipt);
        phase = "pending";
        byte[] raw = OfflineTurnStorePipe.publish(session.callback, request("publish", fields), image, deadline);
        Map<String, Object> data = response("publish", raw);
        require("committed".equals(phase) && data.equals(fields("ticket", ticket, "generation", generation,
                "imageHash", imageHash, "turnReceipt", expectedReceipt)), MISMATCH);
        check();
        session.updateHead(generation, imageHash, image);
    }

    /** 两次回查分别使用独立传入的 FD，不能拿本地候选或第一次复验结果替代磁盘读回。 */
    byte[] verify(byte[] raw, ParcelFileDescriptor fd) throws IOException {
        check();
        String previous = phase;
        require("pending".equals(previous) || "candidate".equals(previous), CONFLICT);
        Map<String, Object> envelope = decode(raw, 32768);
        keys(envelope, "protocol", "op", "requestId", "runEpoch", "bindingHash", "params");
        checkIdentity("verifyImage", envelope);
        Map<String, Object> fields = object(envelope.get("params"));
        keys(fields, "ticket", "phase", "verifyId", "generation", "imageHash", "migrationsHash", "turnReceipt", "bytes");
        String id = field(fields, "verifyId", UUID_V4);
        String next = "pending".equals(previous) ? "candidate" : "committed";
        require(!id.equals(candidateVerifyId) && !id.equals(requestId) && next.equals(fields.get("phase"))
                && ticket.equals(fields.get("ticket")) && generation.equals(fields.get("generation"))
                && imageHash.equals(fields.get("imageHash")) && imageBytes == count(fields, "bytes")
                && session.assets.migrationsHash.equals(fields.get("migrationsHash"))
                && expectedReceipt.equals(fields.get("turnReceipt")), SCOPE);
        byte[] image = OfflineTurnStorePipe.read(fd, imageBytes, deadline);
        require(imageHash.equals(digest(image)), MISMATCH);
        check();
        Map<String, Object> verify = fields("dbBinding", session.dbBinding, "migrationsHash", session.assets.migrationsHash);
        OfflineWorkerSession.WorkerReply store = session.worker.call("verifyStore", id, bindingHash,
                session.stableBinding, generation, imageHash, verify, image, deadline);
        require(store.body.length == 0 && store.data.equals(fields("storeValid", true,
                "migrationsHash", session.assets.migrationsHash)), MISMATCH);
        Map<String, Object> actual = inspect(image, generation, imageHash, freshId());
        require(expectedStart.equals(actual.get("start"))
                && java.util.Objects.equals(expectedCompletion, actual.get("completion")), MISMATCH);
        fields.remove("bytes");
        fields.put("valid", true);
        envelope.remove("params");
        envelope.put("ok", true);
        envelope.put("data", fields);
        byte[] response = bytes(envelope);
        check();
        if ("candidate".equals(next)) candidateVerifyId = id;
        phase = next;
        return response;
    }

    private void release(String reason) throws IOException, RemoteException {
        check();
        byte[] raw = session.callback.release(request("release", fields("ticket", ticket, "reason", reason)));
        require(response("release", raw).equals(fields("ticket", ticket, "released", true)), MISMATCH);
        check();
    }

    private byte[] request(String op, Map<String, Object> data) throws IOException {
        check();
        return bytes(fields("protocol", PROTOCOL, "op", op, "requestId", requestId, "runEpoch", epoch,
                "bindingHash", bindingHash, "params", data));
    }

    private void checkIdentity(String op, Map<String, Object> value) throws IOException {
        require(PROTOCOL.equals(value.get("protocol")) && op.equals(value.get("op"))
                && requestId.equals(value.get("requestId")) && epoch.equals(value.get("runEpoch"))
                && bindingHash.equals(value.get("bindingHash")), MISMATCH);
    }

    private Map<String, Object> response(String op, byte[] raw) throws IOException {
        check();
        Map<String, Object> value = decode(raw, 32768);
        if (Boolean.FALSE.equals(value.get("ok"))) {
            keys(value, "protocol", "op", "requestId", "runEpoch", "bindingHash", "ok", "error");
            // 身份尚未通过核验时可以只返回错误码。非空字段仍逐项匹配，不能更换本轮身份。
            require(PROTOCOL.equals(value.get("protocol")) && op.equals(value.get("op"))
                    && (value.get("requestId") == null || requestId.equals(value.get("requestId")))
                    && (value.get("runEpoch") == null || epoch.equals(value.get("runEpoch")))
                    && (value.get("bindingHash") == null || bindingHash.equals(value.get("bindingHash"))), MISMATCH);
            Map<String, Object> error = object(value.get("error"));
            keys(error, "code");
            throw new IOException(code(error.get("code")));
        }
        checkIdentity(op, value);
        keys(value, "protocol", "op", "requestId", "runEpoch", "bindingHash", "ok", "data");
        require(Boolean.TRUE.equals(value.get("ok")), MISMATCH);
        return object(value.get("data"));
    }

    static byte[] verifyFailure(String error) {
        Map<String, Object> envelope = new LinkedHashMap<>();
        envelope.put("protocol", PROTOCOL);
        envelope.put("op", "verifyImage");
        envelope.put("requestId", null);
        envelope.put("runEpoch", null);
        envelope.put("bindingHash", null);
        envelope.put("ok", false);
        envelope.put("error", fields("code", code(error)));
        return bytes(envelope);
    }

    private static String code(Object value) {
        if (value instanceof String name && Arrays.asList(INVALID, SCOPE, MISMATCH, CONFLICT, TIMEOUT,
                "OPENCODE_IPC_BUSY", "OPENCODE_IPC_STALE_EPOCH", "OPENCODE_IPC_LIMIT", "OPENCODE_IPC_NOT_FOUND",
                "OPENCODE_WORKER_PROTOCOL", "OPENCODE_DB_IMAGE_INVALID", "OPENCODE_MIGRATION_MISMATCH")
                .contains(name)) return name;
        return UNAVAILABLE;
    }

    // Map.of 要到 Android 30 才有。这里直接构建只读对象，避免低版本依赖特定 D8 回写规则。
    static Map<String, Object> fields(Object... entries) {
        if ((entries.length & 1) != 0) throw new IllegalArgumentException(INVALID);
        Map<String, Object> value = new LinkedHashMap<>();
        for (int i = 0; i < entries.length; i += 2) {
            if (!(entries[i] instanceof String key) || value.containsKey(key)) throw new IllegalArgumentException(INVALID);
            value.put(key, entries[i + 1]);
        }
        return java.util.Collections.unmodifiableMap(value);
    }

    private static byte[] bytes(Object value) {
        return canonical(value).getBytes(StandardCharsets.UTF_8);
    }

    static Map<String, Object> decode(byte[] raw, int limit) throws IOException {
        require(raw != null && raw.length > 0 && raw.length <= limit, INVALID);
        // JsonReader 默认会替换损坏的 UTF-8，协议层须先拒绝不可解码的原字节。
        StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(raw));
        return OfflineWorkerSession.readObject(raw);
    }

    private static String freshId() { return UUID.randomUUID().toString(); }

    private static String field(Map<String, Object> value, String key, String pattern) throws IOException {
        if (value.get(key) instanceof String text && text.matches(pattern)) return text;
        throw new IOException(INVALID);
    }

    private static long count(Map<String, Object> value, String key) throws IOException {
        Object n = value.get(key);
        if (n instanceof Long || n instanceof Integer) return ((Number) n).longValue();
        throw new IOException(INVALID);
    }

    private static long counter(String text) throws IOException {
        try { return Long.parseLong(text); }
        catch (NumberFormatException error) { throw new IOException(INVALID, error); }
    }

    private static Map<String, Object> object(Object raw) throws IOException {
        if (!(raw instanceof Map<?, ?> map)) throw new IOException(INVALID);
        Map<String, Object> value = new LinkedHashMap<>();
        for (Map.Entry<?, ?> row : map.entrySet()) {
            if (!(row.getKey() instanceof String key)) throw new IOException(INVALID);
            value.put(key, row.getValue());
        }
        return value;
    }

    private static void keys(Map<String, Object> value, String... names) throws IOException {
        require(value.keySet().equals(new HashSet<>(Arrays.asList(names))), INVALID);
    }

    private static void require(boolean ok, String code) throws IOException {
        if (!ok) throw new IOException(code);
    }
}
