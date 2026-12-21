package com.aimeta.gamegen.opencode;

import static com.aimeta.gamegen.opencode.OfflineTurnStore.fields;

import android.content.Context;
import android.os.Binder;
import android.os.IBinder;
import android.os.Looper;
import android.os.ParcelFileDescriptor;
import android.os.RemoteException;

import com.aimeta.gamegen.opencode.ipc.v1.IOpenCodeOfflineSession;
import com.aimeta.gamegen.opencode.ipc.v1.OpenCodeReadReply;
import com.aimeta.gamegen.opencode.store.v1.IOpenCodeImageStore;
import com.aimeta.gamegen.opencode.store.v1.IOpenCodeStoreControl;
import com.aimeta.gamegen.opencode.store.v1.OpenCodeCheckoutReply;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.Callable;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.FutureTask;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

/** 预置 OpenCode 的存储控制面；宿主回调负责最终持久化，本类只处理受管映像与授权。 */
public final class OfflineStoreControl {
    private static final String PROTOCOL = "gg-android-opencode-store-binder/1";
    private static final String SESSION_PROTOCOL = "gg-android-opencode-offline-session/1";
    private static final int MAX_ENVELOPE = 32768;
    private static final int MAX_IMAGE = 8 * 1024 * 1024;
    private static final int MAX_PAGE = 2 * 1024 * 1024;
    private static final String INVALID = "OPENCODE_IPC_INVALID_REQUEST";
    private static final String MISMATCH = "OPENCODE_IPC_IDENTITY_MISMATCH";
    private static final String UNAVAILABLE = "OPENCODE_IPC_UNAVAILABLE";
    private static final String BUSY = "OPENCODE_IPC_BUSY";
    private static final String TIMEOUT = "OPENCODE_IPC_TIMEOUT";
    private static final String STALE = "OPENCODE_IPC_STALE_EPOCH";
    private static final String CONFLICT = "OPENCODE_IPC_CONFLICT";
    private static final String SCOPE = "OPENCODE_IPC_SCOPE_MISMATCH";
    private static final String NOT_FOUND = "OPENCODE_IPC_NOT_FOUND";
    private static final String LIMIT = "OPENCODE_IPC_LIMIT";
    private final ThreadPoolExecutor CONTROL = new ThreadPoolExecutor(0, 1, 30L, TimeUnit.SECONDS,
            new LinkedBlockingQueue<>(1), runnable -> daemon("GameGenOpenCodeStoreControl", runnable),
            new ThreadPoolExecutor.AbortPolicy());
    private final ThreadPoolExecutor VERIFY = new ThreadPoolExecutor(0, 1, 30L, TimeUnit.SECONDS,
            new LinkedBlockingQueue<>(1), runnable -> daemon("GameGenOpenCodeVerify", runnable),
            new ThreadPoolExecutor.AbortPolicy());

    private final Context context;
    private final Map<IBinder, StoreSession> sessions = new ConcurrentHashMap<>();
    private final AtomicReference<StoreSession> active = new AtomicReference<>();
    private final AtomicBoolean verifyBusy = new AtomicBoolean();
    private volatile boolean destroyed;

    public OfflineStoreControl(Context context) { this.context = context; }

    public IOpenCodeStoreControl binder() { return new Control(); }

    /** 只复用本次 attach、握手和已验证的 readSession 对应关系。不能用新 epoch 承接旧回调。 */
    public String requireTurnScope(int uid, String epoch, String bindingHash, String upstreamSessionId)
            throws IOException {
        StoreSession current = turnSession(uid, epoch, bindingHash);
        if (upstreamSessionId == null) return null;
        String local = current.localSessions.get(upstreamSessionId);
        require(local != null && current == active.get() && epoch.equals(current.epoch), SCOPE);
        return local;
    }

    /** startTurn 外层没有 bindingHash，只能从当代、同 UID 的已附着会话取得。 */
    public String turnBinding(int uid, String epoch) throws IOException {
        StoreSession current = active.get();
        require(current != null && current.attached, STALE);
        String binding = current.bindingHash;
        require(current == turnSession(uid, epoch, binding), STALE);
        return binding;
    }

    private StoreSession turnSession(int uid, String epoch, String bindingHash) throws IOException {
        StoreSession current = active.get();
        require(current != null && current.prepared && current.epoch.equals(epoch), STALE);
        require(uid == current.ownerUid && current.bindingHash.equals(bindingHash), SCOPE);
        current.assets.verifyCaller(context, uid);
        current.requireActive();
        // 首次合法轮次调用才读取扩展，作用域查询及复验也必须经过同一入口。
        current.requireTurnWorker();
        return current;
    }

    /** 单次调用只领取一张票。params 不含 dbBinding，start 的 localSessionId 可由已读映射补齐。
     * result 只在 persistTurnResult 时传规范 JSON 原字节。返回原 worker 的 data，禁止在这里等模型。 */
    public Map<String, Object> turn(int uid, String epoch, String bindingHash, String requestId,
            String task, Map<String, Object> params, byte[] result, long deadlineNanos) throws IOException {
        require(Looper.myLooper() != Looper.getMainLooper() && uuid(requestId) && params != null, INVALID);
        StoreSession session = turnSession(uid, epoch, bindingHash);
        long now = System.nanoTime();
        long remaining = Math.min(deadlineNanos - now, TimeUnit.SECONDS.toNanos(15));
        require(remaining > 0, TIMEOUT);
        long end = now + remaining;
        Map<String, Object> fields = new LinkedHashMap<>(params);
        require(!fields.containsKey("dbBinding"), INVALID);
        if (OfflineTurnStore.START.equals(task)) {
            String local = requireTurnScope(uid, epoch, bindingHash, text(fields, "upstreamSessionId"));
            require(!fields.containsKey("localSessionId") || local.equals(fields.get("localSessionId")), SCOPE);
            fields.put("localSessionId", local);
        }
        require(result == null || result.length <= 262144, LIMIT);
        byte[] suffix = result == null ? null : result.clone();
        return dispatch(CONTROL, end, session, () -> {
            require(session == turnSession(uid, epoch, bindingHash) && session.headImage != null, STALE);
            fields.put("dbBinding", session.dbBinding);
            OfflineTurnStore grant = new OfflineTurnStore(session, epoch, bindingHash, requestId, task,
                    fields, end, session::requireActive);
            session.turnGrant = grant;
            try {
                return grant.execute(suffix);
            } finally {
                session.turnGrant = null;
            }
        });
    }

    public void closeAll() {
        destroyed = true;
        StoreSession current = active.getAndSet(null);
        if (current != null) current.close();
        for (StoreSession session : sessions.values()) session.close();
        sessions.clear();
        for (Runnable pending : CONTROL.shutdownNow()) if (pending instanceof FutureTask<?> task) task.cancel(false);
        for (Runnable pending : VERIFY.shutdownNow()) if (pending instanceof FutureTask<?> task) task.cancel(false);
    }

    private final class Control extends IOpenCodeStoreControl.Stub {
        @Override public IOpenCodeOfflineSession openSession(IBinder lifetime) {
            int uid = Binder.getCallingUid();
            // 已安装 PIE 要求 API 28。低版本保留编辑器，不能尝试启动这个组件。
            if (android.os.Build.VERSION.SDK_INT < 28 || destroyed || lifetime == null || lifetime instanceof Binder
                    || uid / 100000 != android.os.Process.myUid() / 100000) return null;
            try {
                if (Looper.myLooper() == Looper.getMainLooper()) return null;
                OfflineServiceAssets assets = OfflineServiceAssets.load(context);
                assets.verifyCaller(context, uid);
                StoreSession session = new StoreSession(lifetime, uid);
                lifetime.linkToDeath(session.death, 0);
                sessions.put(session.asBinder(), session);
                if (destroyed || session.closed || !lifetime.isBinderAlive()) {
                    sessions.remove(session.asBinder());
                    session.close();
                    return null;
                }
                return session;
            } catch (RemoteException error) {
                return null;
            } catch (IOException | RuntimeException error) {
                return null;
            }
        }

        @Override public byte[] attach(IOpenCodeOfflineSession session, byte[] request, IOpenCodeImageStore store) {
            int uid = Binder.getCallingUid();
            if (!(session instanceof StoreSession target)) return error(null, null, null, MISMATCH);
            return control(target, () -> OfflineStoreControl.this.attach(session, request, store, uid), 2000);
        }

        @Override public byte[] prepareStore(byte[] request) {
            int uid = Binder.getCallingUid();
            return control(active.get(), () -> prepare(request, uid), 15000);
        }

        @Override public byte[] verifyImage(byte[] request, ParcelFileDescriptor image) {
            int uid = Binder.getCallingUid();
            StoreSession session = active.get();
            OfflineTurnStore grant = session == null ? null : session.turnGrant;
            if (grant != null) return verifyTurn(uid, session, grant, request, image);
            // 迟到的 turn 回查只能失败，不能借旧协议的异常处理撤销一条新连接。
            if (request != null && request.length <= MAX_ENVELOPE) {
                try {
                    if (OfflineTurnStore.PROTOCOL.equals(OfflineWorkerSession.readObject(request).get("protocol"))) {
                        try (ParcelFileDescriptor unused = image) { return OfflineTurnStore.verifyFailure(STALE); }
                    }
                } catch (IOException ignored) {
                    // 旧通道仍按原规则检查完整请求。
                }
            }
            try (ParcelFileDescriptor owned = image) {
                if (session == null || session.candidateDeadline == 0 || owned == null) {
                    return error(null, null, null, STALE);
                }
                if (!verifyBusy.compareAndSet(false, true)) return error(null, null, null, BUSY);
                try {
                    return dispatch(VERIFY, session.candidateDeadline, null,
                            () -> verify(session, request, owned, uid));
                } finally {
                    verifyBusy.set(false);
                }
            } catch (IOException error) {
                return error(null, null, null, error.getMessage());
            }
        }

        @Override public byte[] detach(byte[] request) {
            int uid = Binder.getCallingUid();
            return control(active.get(), () -> OfflineStoreControl.this.detach(request, uid), 2000);
        }
    }

    /** 不能排入正在等待 callback.publish 的 CONTROL。复验沿用该张票的截止时间，不另开时间预算。 */
    private byte[] verifyTurn(int uid, StoreSession session, OfflineTurnStore grant, byte[] request,
            ParcelFileDescriptor image) {
        try (ParcelFileDescriptor owned = image) {
            if (owned == null || Looper.myLooper() == Looper.getMainLooper()) return OfflineTurnStore.verifyFailure(INVALID);
            if (!verifyBusy.compareAndSet(false, true)) return OfflineTurnStore.verifyFailure(BUSY);
            try {
                return dispatch(VERIFY, grant.deadline, null, () -> {
                    require(session == turnSession(uid, session.epoch, session.bindingHash)
                            && session.turnGrant == grant, STALE);
                    return grant.verify(request, owned);
                });
            } catch (IOException error) {
                return OfflineTurnStore.verifyFailure(error.getMessage());
            } finally {
                verifyBusy.set(false);
            }
        } catch (IOException error) {
            return OfflineTurnStore.verifyFailure(UNAVAILABLE);
        }
    }

    private byte[] attach(IOpenCodeOfflineSession session, byte[] raw, IOpenCodeImageStore store, int uid) throws IOException {
        StoreSession current = session instanceof StoreSession ? (StoreSession) session : null;
        if (current == null || current != active.get() || store == null || uid != current.ownerUid
                || current.closed || current.attached || sessions.get(current.asBinder()) != current) throw new IOException(MISMATCH);
        current.assets.verifyCaller(context, uid);
        Map<String, Object> value = storeRequest(raw, "attach", "requestId", "runEpoch", "bindingHash", "params");
        String requestId = text(value, "requestId");
        String epoch = text(value, "runEpoch");
        String bindingHash = text(value, "bindingHash");
        Map<String, Object> params = strings(value.get("params"));
        keys(params, "handshakeId", "challenge", "policyHash", "closureHash", "migrationsHash");
        require(current.epoch.equals(epoch) && current.bindingHash.equals(bindingHash)
                && current.handshakeId.equals(text(params, "handshakeId"))
                && current.assets.closureHash.equals(text(params, "closureHash"))
                && current.assets.migrationsHash.equals(text(params, "migrationsHash"))
                && "sha256:df6bcbf72e501e0b4fea78ef8971134e4662b7deaa2350589624dc9713f40cf0".equals(text(params, "policyHash"))
                && text(params, "challenge").matches("[0-9a-f]{64}"), SCOPE);
        require(store.asBinder() != null && !(store.asBinder() instanceof Binder) && callbackDescriptor(store), MISMATCH);
        try {
            store.asBinder().linkToDeath(current.death, 0);
        } catch (RemoteException error) {
            throw new IOException(UNAVAILABLE, error);
        }
        synchronized (current) {
            if (!current.closed) current.callback = store;
        }
        if (current.closed) {
            current.unlink(store.asBinder());
            throw new IOException(STALE);
        }
        byte[] confirm = storeRequestEnvelope("confirm", requestId, epoch, bindingHash, new LinkedHashMap<>(params));
        Map<String, Object> data;
        try { data = storeData(store.confirm(confirm), "confirm", requestId, epoch, bindingHash); }
        catch (RemoteException error) { throw new IOException(UNAVAILABLE, error); }
        require(Boolean.TRUE.equals(data.get("accepted")) && text(params, "challenge").equals(text(data, "challenge")), MISMATCH);
        current.attached = true;
        current.requireActive();
        Map<String, Object> response = new LinkedHashMap<>(params);
        response.put("attached", true);
        return storeEnvelope("attach", requestId, epoch, bindingHash, true, response);
    }

    private byte[] prepare(byte[] raw, int uid) throws IOException {
        StoreSession current = active.get();
        if (current == null || !current.attached) throw new IOException(STALE);
        current.assets.verifyCaller(context, uid);
        Map<String, Object> value = storeRequest(raw, "prepareStore", "requestId", "runEpoch", "bindingHash", "params");
        String requestId = text(value, "requestId");
        String epoch = text(value, "runEpoch");
        String bindingHash = text(value, "bindingHash");
        Map<String, Object> params = strings(value.get("params"));
        keys(params, "task", "requestHash");
        String task = text(params, "task");
        String requestHash = text(params, "requestHash");
        require(current.epoch.equals(epoch) && current.bindingHash.equals(bindingHash), SCOPE);
        Map<String, Object> workerParams = new LinkedHashMap<>();
        workerParams.put("dbBinding", current.dbBinding);
        if ("initStore".equals(task)) workerParams.put("toMigrationsHash", current.assets.migrationsHash);
        else workerParams.put("migrationsHash", current.assets.migrationsHash);
        Map<String, Object> preimage = new LinkedHashMap<>();
        preimage.put("op", task);
        preimage.put("bindingHash", bindingHash);
        preimage.put("params", workerParams);
        String expectedHash = OfflineWorkerSession.digest(OfflineWorkerSession.canonical(preimage).getBytes(StandardCharsets.UTF_8));
        require(expectedHash.equals(requestHash) && current.ownerUid == uid, SCOPE);
        require("initStore".equals(task) || "verifyStore".equals(task), INVALID);
        current.requireActive();
        // 握手只建身份；较慢的 PIE 校验及冷启动计入 prepareStore 的 15 秒，不能挤占 2 秒握手。
        require(current.worker == null && !current.prepared, CONFLICT);
        OfflineWorkerSession started = current.assets.startWorker(context, current.principal, current.project,
                current.store, current.epoch, deadline());
        synchronized (current) {
            if (current.closed || Thread.currentThread().isInterrupted()) {
                started.close();
                throw new IOException(STALE);
            }
            current.worker = started;
        }
        current.requireActive();
        if ("initStore".equals(task)) {
            current.checkout(task, "write", requestHash, null, requestId);
            OfflineWorkerSession.WorkerReply reply = current.worker.call("initStore", requestId, bindingHash,
                    current.stableBinding, "0", null, workerParams, new byte[0], deadline());
            require(current.assets.migrationsHash.equals(text(reply.data, "toMigrationsHash")) && reply.body.length >= 512, MISMATCH);
            current.publishCandidate(null, reply.body, task, requestId);
            current.release("finish", null, requestId);
            current.requireActive();
            current.prepared = true;
            return storeEnvelope("prepareStore", requestId, epoch, bindingHash, true,
                    fields("task", task, "head", fields("generation", current.headGeneration, "imageHash", current.headHash),
                            "migrationsHash", current.assets.migrationsHash));
        }
        OpenCodeCheckoutReply checkout = current.checkout(task, "read", requestHash, null, requestId);
        OfflineWorkerSession.WorkerReply reply = current.worker.call("verifyStore", requestId, bindingHash,
                current.stableBinding, current.headGeneration, current.headHash, workerParams, current.headImage, deadline());
        require(Boolean.TRUE.equals(reply.data.get("storeValid"))
                && current.assets.migrationsHash.equals(text(reply.data, "migrationsHash")), MISMATCH);
        current.release("read_complete", null, requestId);
        current.requireActive();
        current.prepared = true;
        return storeEnvelope("prepareStore", requestId, epoch, bindingHash, true,
                fields("task", task, "head", fields("generation", current.headGeneration, "imageHash", current.headHash),
                        "migrationsHash", current.assets.migrationsHash));
    }

    private byte[] verify(StoreSession current, byte[] raw, ParcelFileDescriptor image, int uid) throws IOException {
        current.requireActive();
        require(current.ownerUid == uid && current.candidateDeadline == deadline(), STALE);
        current.assets.verifyCaller(context, uid);
        Map<String, Object> value = storeRequest(raw, "verifyImage", "requestId", "runEpoch", "bindingHash", "params");
        String requestId = text(value, "requestId");
        String epoch = text(value, "runEpoch");
        String bindingHash = text(value, "bindingHash");
        Map<String, Object> params = strings(value.get("params"));
        keys(params, "ticket", "phase", "verifyId", "generation", "imageHash", "migrationsHash", "createReceipt", "bytes");
        require(current.epoch.equals(epoch) && current.bindingHash.equals(bindingHash)
                && current.ticket.equals(params.get("ticket")) && requestId.equals(current.candidateRequestId)
                && uuid(text(params, "verifyId")) && !params.get("verifyId").equals(current.candidateVerifyId)
                && current.candidateGeneration != null && current.candidateGeneration.equals(text(params, "generation"))
                && current.candidateHash.equals(text(params, "imageHash"))
                && current.assets.migrationsHash.equals(text(params, "migrationsHash"))
                && java.util.Objects.equals(current.candidateReceipt, params.get("createReceipt"))
                && current.candidateBytes == number(params, "bytes"), SCOPE);
        String phase = text(params, "phase");
        if ("candidate".equals(phase)) require(current.verificationPhase == null, CONFLICT);
        else if ("committed".equals(phase)) require("candidate".equals(current.verificationPhase), CONFLICT);
        else throw new IOException(INVALID);
        byte[] bytes = OfflineTurnStorePipe.read(image, current.candidateBytes, deadline());
        require(current.candidateHash.equals(OfflineWorkerSession.digest(bytes)), MISMATCH);
        Map<String, Object> workerParams = new LinkedHashMap<>();
        workerParams.put("dbBinding", current.dbBinding);
        workerParams.put("migrationsHash", current.assets.migrationsHash);
        OfflineWorkerSession.WorkerReply reply = current.worker.call("verifyStore", requestId, bindingHash,
                current.stableBinding, current.candidateGeneration, current.candidateHash, workerParams, bytes, deadline());
        require(Boolean.TRUE.equals(reply.data.get("storeValid"))
                && current.assets.migrationsHash.equals(text(reply.data, "migrationsHash")), MISMATCH);
        if (current.candidateReceipt != null) {
            Map<String, Object> statusParams = new LinkedHashMap<>();
            statusParams.put("dbBinding", current.dbBinding);
            statusParams.put("targetRequestId", current.candidateRequestId);
            statusParams.put("localSessionId", current.candidateLocalSessionId);
            OfflineWorkerSession.WorkerReply statusReply = current.worker.call("getCreateStatus", requestId, bindingHash,
                    current.stableBinding, current.candidateGeneration, current.candidateHash, statusParams, bytes, deadline());
            require("known".equals(text(statusReply.data, "status"))
                    && current.candidateLocalSessionId.equals(text(statusReply.data, "localSessionId"))
                    && current.candidateReceipt.get("upstreamSessionId").equals(text(statusReply.data, "upstreamSessionId"))
                    && current.candidateReceipt.get("originalRequestHash").equals(text(statusReply.data, "originalRequestHash")), MISMATCH);
        }
        current.requireActive();
        require(current.candidateDeadline == deadline(), STALE);
        current.candidateVerifyId = text(params, "verifyId");
        current.verificationPhase = phase;
        Map<String, Object> response = new LinkedHashMap<>(params);
        // VerifyImageReply.data 不回显请求长度；严格 Schema 禁止额外 bytes 字段。
        response.remove("bytes");
        response.put("valid", true);
        return storeEnvelope("verifyImage", requestId, epoch, bindingHash, true, response);
    }

    private byte[] detach(byte[] raw, int uid) throws IOException {
        StoreSession current = active.get();
        if (current == null) throw new IOException(STALE);
        current.assets.verifyCaller(context, uid);
        Map<String, Object> value = storeRequest(raw, "detach", "requestId", "runEpoch", "bindingHash", "params");
        String requestId = text(value, "requestId");
        String epoch = text(value, "runEpoch");
        String bindingHash = text(value, "bindingHash");
        require(uid == current.ownerUid && current.epoch.equals(epoch) && current.bindingHash.equals(bindingHash), SCOPE);
        current.close();
        return storeEnvelope("detach", requestId, epoch, bindingHash, true, fields("detached", true));
    }

    final class StoreSession extends IOpenCodeOfflineSession.Stub {
        final Map<String, String> localSessions = new ConcurrentHashMap<>();
        volatile OfflineTurnStore turnGrant;
        final int ownerUid;
        final IBinder lifetime;
        final IBinder.DeathRecipient death = this::close;
        volatile boolean prepared;
        volatile boolean turnWorkerChecked;
        OfflineServiceAssets assets;
        OfflineWorkerSession worker;
        String epoch;
        String currentRequestId;
        String currentEpoch;
        String handshakeId;
        String principal;
        String project;
        String store;
        String bindingHash;
        String stableBinding;
        Map<String, Object> dbBinding;
        IOpenCodeImageStore callback;
        volatile boolean attached;
        volatile boolean closed;
        String headGeneration = "0";
        String headHash;
        byte[] headImage;
        Map<String, Object> ticket;
        String candidateGeneration;
        String candidateHash;
        Map<String, Object> candidateReceipt;
        int candidateBytes;
        String candidateRequestId;
        String candidateLocalSessionId;
        String candidateVerifyId;
        volatile String verificationPhase;
        volatile long candidateDeadline;

        StoreSession(IBinder lifetime, int uid) { this.lifetime = lifetime; this.ownerUid = uid; }

        void requireActive() throws IOException {
            require(!destroyed && this == active.get() && attached && !closed && lifetime.isBinderAlive()
                    && callback != null && callback.asBinder().isBinderAlive(), STALE);
        }

        void requireTurnWorker() throws IOException {
            if (!turnWorkerChecked) {
                OfflineTurnStore.checkWorkerProfile(context, assets);
                turnWorkerChecked = true;
            }
            requireActive();
        }

        @Override public byte[] handshake(byte[] request) {
            int uid = Binder.getCallingUid();
            return sessionControl(this, () -> handshake(uid, request), 2000);
        }
        @Override public byte[] health(byte[] request) {
            int uid = Binder.getCallingUid();
            return sessionControl(this, () -> healthCurrent(uid, request), 2000);
        }
        @Override public byte[] createSession(byte[] request) {
            int uid = Binder.getCallingUid();
            return sessionControl(this, () -> create(request, uid), 15000);
        }
        @Override public OpenCodeReadReply readSession(byte[] request) {
            int uid = Binder.getCallingUid();
            try {
                return dispatch(CONTROL, endAfter(15000), this, () -> read(request, uid));
            } catch (IOException error) {
                return readFailure(error.getMessage());
            }
        }
        @Override public byte[] getCreateStatus(byte[] request) {
            int uid = Binder.getCallingUid();
            return sessionControl(this, () -> status(request, uid), 15000);
        }

        private byte[] handshake(int uid, byte[] raw) throws IOException {
            Map<String, Object> value = sessionRequest(raw, "protocol", "requestId", "nonce", "localPrincipalId",
                    "projectId", "serviceStoreId", "expected");
            String requestId = text(value, "requestId");
            currentRequestId = requestId;
            String nonce = text(value, "nonce");
            String principal = text(value, "localPrincipalId");
            String project = text(value, "projectId");
            String store = text(value, "serviceStoreId");
            require(SESSION_PROTOCOL.equals(value.get("protocol")) && uuid(requestId) && uuid(principal)
                    && uuid(project) && uuid(store) && nonce.matches("[0-9a-f]{64}"), INVALID);
            OfflineServiceAssets loaded = OfflineServiceAssets.load(context);
            loaded.verifyCaller(context, uid);
            Map<String, Object> expected = strings(value.get("expected"));
            require(loaded.binding.equals(expected), MISMATCH);
            require(ownerUid == uid && !closed && this.epoch == null && lifetime.isBinderAlive(), STALE);
            String epoch = UUID.randomUUID().toString();
            currentEpoch = epoch;
            this.assets = loaded;
            this.epoch = epoch;
            this.handshakeId = requestId;
            this.principal = principal;
            this.project = project;
            this.store = store;
            this.bindingHash = loaded.bindingHash(principal, project, store);
            this.stableBinding = loaded.stableBinding(principal, project, store);
            this.dbBinding = loaded.dbBinding(principal, project, store);
            // 已撤销的子对象不能重激活；新连接必须携带独立 lifetime。只更换表项，不跨 Binder 持锁。
            StoreSession previous;
            synchronized (this) {
                require(!destroyed && !closed && !Thread.currentThread().isInterrupted()
                        && sessions.get(asBinder()) == this && lifetime.isBinderAlive(), STALE);
                previous = active.getAndSet(this);
            }
            if (previous != null && previous != this) previous.close();
            Map<String, Object> data = new LinkedHashMap<>();
            data.put("nonce", nonce);
            data.put("binding", expected);
            return envelope(requestId, epoch, true, data);
        }

        private byte[] healthCurrent(int uid, byte[] raw) throws IOException {
            Map<String, Object> value = sessionRequest(raw, "protocol", "requestId", "runEpoch");
            String requestId = text(value, "requestId");
            String epoch = text(value, "runEpoch");
            currentRequestId = requestId;
            currentEpoch = epoch;
            require(SESSION_PROTOCOL.equals(value.get("protocol")) && uuid(requestId) && uuid(epoch), INVALID);
            require(prepared && uid == ownerUid && epoch.equals(this.epoch), STALE);
            requireActive();
            assets.verifyCaller(context, uid);
            Map<String, Object> data = worker.health(requestId, deadline());
            Map<String, Object> projected = new LinkedHashMap<>();
            projected.put("healthy", true);
            projected.put("version", "1.3.14");
            require(Boolean.TRUE.equals(data.get("healthy")) && "1.3.14".equals(data.get("openCodeVersion")), MISMATCH);
            return envelope(requestId, epoch, true, projected);
        }

        private byte[] create(byte[] raw, int uid) throws IOException {
            require(prepared && uid == ownerUid && headImage != null, UNAVAILABLE);
            requireActive();
            assets.verifyCaller(context, uid);
            Map<String, Object> value = sessionRequest(raw, "protocol", "requestId", "runEpoch", "localSessionId");
            String requestId = text(value, "requestId");
            String epoch = text(value, "runEpoch");
            String local = text(value, "localSessionId");
            currentRequestId = requestId;
            currentEpoch = epoch;
            require(SESSION_PROTOCOL.equals(value.get("protocol")) && uuid(requestId) && uuid(epoch) && uuid(local), INVALID);
            require(epoch.equals(this.epoch), STALE);
            Map<String, Object> params = new LinkedHashMap<>();
            params.put("dbBinding", dbBinding);
            params.put("localSessionId", local);
            // 先领取本次已授权 head，然后才生成候选。不可用握手时缓存的旧映像覆盖较新提交。
            String original = OfflineWorkerSession.digest(OfflineWorkerSession.canonical(Arrays.asList(
                    stableBinding, requestId, local)).getBytes(StandardCharsets.UTF_8));
            checkout("createSession", "write", original, local, requestId);
            OfflineWorkerSession.WorkerReply reply = worker.call("createSession", requestId, bindingHash,
                    stableBinding, headGeneration, headHash, params, headImage, deadline());
            String upstream = text(reply.data, "upstreamSessionId");
            String outcome = text(reply.data, "outcome");
            if ("created".equals(outcome)) {
                Map<String, Object> receipt = new LinkedHashMap<>();
                receipt.put("localSessionId", local);
                receipt.put("upstreamSessionId", upstream);
                receipt.put("originalRequestHash", original);
                publishCandidate(receipt, reply.body, "createSession", requestId);
                release("finish", null, requestId);
            } else {
                require("existing".equals(outcome), MISMATCH);
                release("abandon", null, requestId);
                throw new IOException(CONFLICT);
            }
            Map<String, Object> data = new LinkedHashMap<>();
            data.put("localSessionId", local);
            data.put("upstreamSessionId", upstream);
            return envelope(requestId, epoch, true, data);
        }

        private OpenCodeReadReply read(byte[] raw, int uid) throws IOException {
            require(prepared && uid == ownerUid && headImage != null, UNAVAILABLE);
            requireActive();
            assets.verifyCaller(context, uid);
            Map<String, Object> value = sessionRequest(raw, "protocol", "requestId", "runEpoch", "localSessionId", "upstreamSessionId", "limit");
            String requestId = text(value, "requestId");
            String epoch = text(value, "runEpoch");
            String local = text(value, "localSessionId");
            currentRequestId = requestId;
            currentEpoch = epoch;
            String upstream = text(value, "upstreamSessionId");
            long limit = number(value, "limit");
            require(SESSION_PROTOCOL.equals(value.get("protocol")) && uuid(requestId) && uuid(epoch) && uuid(local), INVALID);
            require(epoch.equals(this.epoch) && limit >= 1 && limit <= 256, STALE);
            Map<String, Object> params = new LinkedHashMap<>();
            params.put("dbBinding", dbBinding);
            params.put("upstreamSessionId", upstream);
            params.put("limit", limit);
            // 读票按本地 ID 计算；worker 请求再使用已确认的上游 ID。
            Map<String, Object> checkoutParams = new LinkedHashMap<>();
            checkoutParams.put("dbBinding", dbBinding);
            checkoutParams.put("localSessionId", local);
            checkoutParams.put("limit", limit);
            String workerHash = requestHash("readSession", params);
            OpenCodeCheckoutReply checkout = checkout("readSession", "read", requestHash("readSession", checkoutParams),
                    local, requestId, limit, null, workerHash);
            OfflineWorkerSession.WorkerReply reply = worker.call("readSession", requestId, bindingHash,
                    stableBinding, headGeneration, headHash, params, headImage, deadline());
            Object boundUpstream = storeData(checkout.envelope, "checkout", requestId, epoch, bindingHash)
                    .get("upstreamSessionId");
            // 旧只读协议允许 upstreamSessionId 为空，workerRequestHash 始终独立绑定了上游 ID。
            require(upstream.equals(text(reply.data, "upstreamSessionId"))
                    && (boundUpstream == null || upstream.equals(boundUpstream)), SCOPE);
            release("read_complete", null, requestId);
            require(upstream.matches("ses[A-Za-z0-9_-]{1,125}") && uid == ownerUid && active.get() == this
                    && attached && !closed && this.epoch.equals(epoch), SCOPE);
            String previous = localSessions.get(upstream);
            require(previous == null ? !localSessions.containsValue(local) : local.equals(previous), CONFLICT);
            OpenCodeReadReply response = new OpenCodeReadReply();
            Map<String, Object> data = new LinkedHashMap<>();
            data.put("localSessionId", local);
            data.put("upstreamSessionId", upstream);
            // 较长的真实助手消息可能超过 Binder 封套上限，保留管道路径并限制正文总字节。
            require(reply.body.length <= MAX_PAGE, LIMIT);
            if (reply.body.length <= MAX_ENVELOPE - 512) {
                data.put("page", fields("mode", "inline", "messages", OfflineWorkerSession.readArray(reply.body)));
                response.envelope = envelope(requestId, epoch, true, data);
                response.messagePage = null;
            } else {
                Map<String, Object> page = new LinkedHashMap<>();
                page.put("mode", "pipe");
                page.put("bytes", reply.body.length);
                page.put("sha256", OfflineWorkerSession.digest(reply.body));
                data.put("page", page);
                response.envelope = envelope(requestId, epoch, true, data);
                response.messagePage = OfflineTurnStorePipe.openPage(reply.body, deadline());
            }
            // 只缓存宿主读票和 worker 都核过、且已完成回包的映射。关闭或重新握手时清空。
            localSessions.put(upstream, local);
            return response;
        }

        private byte[] status(byte[] raw, int uid) throws IOException {
            require(prepared && uid == ownerUid && headImage != null, UNAVAILABLE);
            requireActive();
            assets.verifyCaller(context, uid);
            Map<String, Object> value = sessionRequest(raw, "protocol", "requestId", "runEpoch", "localSessionId", "targetRequestId");
            String requestId = text(value, "requestId");
            String epoch = text(value, "runEpoch");
            String local = text(value, "localSessionId");
            currentRequestId = requestId;
            currentEpoch = epoch;
            String target = text(value, "targetRequestId");
            require(SESSION_PROTOCOL.equals(value.get("protocol")) && uuid(requestId) && uuid(epoch) && uuid(local) && uuid(target), INVALID);
            require(epoch.equals(this.epoch), STALE);
            Map<String, Object> params = new LinkedHashMap<>();
            params.put("dbBinding", dbBinding);
            params.put("targetRequestId", target);
            params.put("localSessionId", local);
            OpenCodeCheckoutReply checkout = checkout("getCreateStatus", "read", requestHash("getCreateStatus", params),
                    local, requestId, null, target, requestHash("getCreateStatus", params));
            OfflineWorkerSession.WorkerReply reply = worker.call("getCreateStatus", requestId, bindingHash,
                    stableBinding, headGeneration, headHash, params, headImage, deadline());
            String status = text(reply.data, "status");
            require("known".equals(status) || "needs_confirmation".equals(status), MISMATCH);
            release("read_complete", reply.data, requestId);
            Map<String, Object> data = new LinkedHashMap<>();
            data.put("state", status);
            data.put("localSessionId", local);
            if ("known".equals(status)) data.put("upstreamSessionId", text(reply.data, "upstreamSessionId"));
            return envelope(requestId, epoch, true, data);
        }

        private OpenCodeCheckoutReply checkout(String task, String mode, String hash, String local, String requestId) throws IOException {
            return checkout(task, mode, hash, local, requestId, null, null, hash);
        }

        private OpenCodeCheckoutReply checkout(String task, String mode, String hash, String local, String requestId,
                Long limit, String target, String workerHash) throws IOException {
            Map<String, Object> params = new LinkedHashMap<>();
            params.put("task", task);
            params.put("mode", mode);
            params.put("requestHash", hash);
            if (local != null) params.put("localSessionId", local);
            if (limit != null) params.put("limit", limit);
            if (target != null) params.put("targetRequestId", target);
            byte[] raw = storeRequestEnvelope("checkout", requestId, epoch, bindingHash, params);
            OpenCodeCheckoutReply reply;
            try { reply = callback.checkout(raw); }
            catch (RemoteException error) { throw new IOException(UNAVAILABLE, error); }
            require(reply != null, UNAVAILABLE);
            try (ParcelFileDescriptor fd = reply.image) {
                Map<String, Object> data = storeData(reply.envelope, "checkout", requestId, epoch, bindingHash);
                ticket = strings(data.get("ticket"));
                require(hash.equals(ticket.get("requestHash")) && uuid(text(ticket, "leaseId")), MISMATCH);
                String generation = text(data, "generation");
                String returnedHash = data.get("sha256") == null ? null : text(data, "sha256");
                long bytes = number(data, "bytes");
                require(assets.migrationsHash.equals(text(data, "migrationsHash"))
                        && workerHash.equals(text(data, "workerRequestHash")), CONFLICT);
                if ("initStore".equals(task)) {
                    require("0".equals(generation) && "0".equals(headGeneration)
                            && returnedHash == null && bytes == 0 && fd == null, CONFLICT);
                } else {
                    require(generation.matches("[1-9][0-9]{0,18}") && returnedHash != null
                            && bytes >= 512 && bytes <= MAX_IMAGE && fd != null, CONFLICT);
                    byte[] image = OfflineTurnStorePipe.read(fd, (int) bytes, deadline());
                    require(returnedHash.equals(OfflineWorkerSession.digest(image)), MISMATCH);
                    updateHead(generation, returnedHash, image);
                }
            }
            return reply;
        }

        // 所有 head 写入都在 CONTROL 串行执行。复验线程只确认各自的 FD，从不修改当前 head。
        void updateHead(String generation, String hash, byte[] image) throws IOException {
            requireActive();
            deadline();
            try {
                long next = Long.parseLong(generation);
                long current = Long.parseLong(headGeneration);
                require(next > current || (next == current && hash.equals(headHash)), CONFLICT);
            } catch (NumberFormatException error) {
                throw new IOException(INVALID, error);
            }
            headGeneration = generation;
            headHash = hash;
            headImage = image;
        }

        private void publishCandidate(Map<String, Object> receipt, byte[] image, String task, String requestId) throws IOException {
            requireActive();
            require(image.length >= 512 && image.length <= MAX_IMAGE && Long.parseLong(headGeneration) < Long.MAX_VALUE, LIMIT);
            String hash = OfflineWorkerSession.digest(image);
            candidateGeneration = "initStore".equals(task) ? "1" : Long.toString(Long.parseLong(headGeneration) + 1);
            candidateHash = hash;
            candidateReceipt = receipt;
            // committed 复验必须对账本次创建的原请求与本地会话，不能沿用空字段。
            candidateRequestId = requestId;
            candidateLocalSessionId = receipt == null ? null : text(receipt, "localSessionId");
            candidateBytes = image.length;
            // 每轮发布重新走 candidate→committed；上一轮已提交映像不能预授权本轮候选。
            verificationPhase = null;
            Map<String, Object> params = new LinkedHashMap<>();
            params.put("ticket", ticket);
            params.put("candidateHash", hash);
            params.put("candidateBytes", image.length);
            params.put("migrationsHash", assets.migrationsHash);
            params.put("baseGeneration", headGeneration);
            params.put("baseImageHash", headHash);
            params.put("createReceipt", receipt);
            byte[] raw = storeRequestEnvelope("publish", requestId, epoch, bindingHash, params);
            Map<String, Object> data;
            candidateVerifyId = null;
            candidateDeadline = deadline();
            try {
                byte[] response = OfflineTurnStorePipe.publish(callback, raw, image, candidateDeadline);
                data = storeData(response, "publish", requestId, epoch, bindingHash);
                require("committed".equals(verificationPhase) && ticket.equals(data.get("ticket"))
                        && candidateGeneration.equals(text(data, "generation")) && hash.equals(text(data, "imageHash"))
                        && java.util.Objects.equals(data.get("createReceipt"), receipt), MISMATCH);
                updateHead(candidateGeneration, hash, image);
            } catch (RemoteException error) {
                throw new IOException(UNAVAILABLE, error);
            } finally {
                candidateDeadline = 0;
            }
        }

        private void release(String reason, Map<String, Object> observation, String requestId) throws IOException {
            Map<String, Object> params = new LinkedHashMap<>();
            params.put("ticket", ticket);
            params.put("reason", reason);
            params.put("observation", observation);
            byte[] raw = storeRequestEnvelope("release", requestId, epoch, bindingHash, params);
            Map<String, Object> data;
            try { data = storeData(callback.release(raw), "release", requestId, epoch, bindingHash); }
            catch (RemoteException error) { throw new IOException(UNAVAILABLE, error); }
            requireActive();
            deadline();
            require(ticket.equals(data.get("ticket")) && Boolean.TRUE.equals(data.get("released")), MISMATCH);
            String state = data.get("state") == null ? null : text(data, "state");
            if (params.get("observation") != null) {
                // 状态查询必须回真实 observation 与 known/needs_confirmation，其余 release 的 state 为空。
                require("known".equals(state) || "needs_confirmation".equals(state), MISMATCH);
            } else {
                require(data.get("state") == null, MISMATCH);
            }
        }

        private String requestHash(String op, Map<String, Object> params) throws IOException {
            Map<String, Object> preimage = new LinkedHashMap<>();
            preimage.put("op", op);
            preimage.put("bindingHash", bindingHash);
            preimage.put("params", params);
            return OfflineWorkerSession.digest(OfflineWorkerSession.canonical(preimage).getBytes(StandardCharsets.UTF_8));
        }

        private void unlink(IBinder binder) {
            try { binder.unlinkToDeath(death, 0); }
            catch (java.util.NoSuchElementException ignored) { /* 已收到死亡通知。 */ }
        }

        void close() {
            synchronized (this) {
                if (closed) return;
                closed = true;
                attached = false;
                prepared = false;
                active.compareAndSet(this, null);
                sessions.remove(asBinder(), this);
                localSessions.clear();
            }
            // 先撤销本连接，回收进程和死亡通知时不持有会话锁。
            if (worker != null) worker.close();
            if (callback != null) unlink(callback.asBinder());
            unlink(lifetime);
        }
    }

    private interface StoreCall { byte[] run() throws IOException; }

    // 复验与普通命令分别排队。线程重用时必须清除本次截止，后续操作不能沿用上一笔的预算。
    private static final ThreadLocal<Long> CALL_END = new ThreadLocal<>();

    private static long endAfter(int millis) {
        return System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(millis);
    }

    private static long deadline() throws IOException {
        Long end = CALL_END.get();
        require(end != null && end - System.nanoTime() > 0 && !Thread.currentThread().isInterrupted(), TIMEOUT);
        return end;
    }

    private static <T> T dispatch(ThreadPoolExecutor executor, long end, StoreSession owner,
            Callable<T> run) throws IOException {
        require(Looper.myLooper() != Looper.getMainLooper(), INVALID);
        AtomicBoolean started = new AtomicBoolean();
        FutureTask<T> task = new FutureTask<>(() -> {
            CALL_END.set(end);
            try {
                started.set(true);
                deadline();
                return run.call();
            } finally {
                CALL_END.remove();
            }
        });
        try {
            executor.execute(task);
            return task.get(Math.max(0L, end - System.nanoTime()), TimeUnit.NANOSECONDS);
        } catch (java.util.concurrent.CancellationException cancelled) {
            throw new IOException(STALE, cancelled);
        } catch (java.util.concurrent.RejectedExecutionException busy) {
            throw new IOException(BUSY, busy);
        } catch (ExecutionException error) {
            if (error.getCause() instanceof IOException io) throw io;
            throw new IOException(UNAVAILABLE, error);
        } catch (InterruptedException | TimeoutException error) {
            task.cancel(true);
            executor.remove(task);
            if (error instanceof InterruptedException) Thread.currentThread().interrupt();
            // 超时只撤销实际启动的原会话。迟到的取消不能读取 active 并关闭其他连接。
            if (owner != null && started.get()) owner.close();
            throw new IOException(error instanceof TimeoutException ? TIMEOUT : UNAVAILABLE, error);
        }
    }

    private byte[] control(StoreSession target, StoreCall call, int timeoutMillis) {
        try {
            return dispatch(CONTROL, endAfter(timeoutMillis), target, () -> {
                require(target != null && target == active.get() && !target.closed, STALE);
                try {
                    return call.run();
                } catch (IOException | RuntimeException failure) {
                    // 已登记死亡通知或已启动 PIE 后，确认或建库中断必须撤销这次半开的连接。
                    if ((!target.attached && target.callback != null) || (!target.prepared && target.worker != null)) {
                        target.close();
                    }
                    throw failure;
                }
            });
        } catch (IOException failure) {
            return error(null, null, null, failure.getMessage());
        }
    }

    private byte[] sessionControl(StoreSession session, StoreCall call, int timeoutMillis) {
        try {
            return dispatch(CONTROL, endAfter(timeoutMillis), session, () -> {
                session.currentRequestId = null;
                session.currentEpoch = null;
                try {
                    return call.run();
                } catch (IOException failure) {
                    return sessionError(session.currentRequestId, session.currentEpoch, failure.getMessage());
                }
            });
        } catch (IOException failure) {
            // 仍在队列或已超时的调用拿不到可信身份，不能回显共享线程的另一笔请求。
            return sessionError(null, null, failure.getMessage());
        }
    }

    private static boolean callbackDescriptor(IOpenCodeImageStore store) {
        try { return IOpenCodeImageStore.Stub.DESCRIPTOR.equals(store.asBinder().getInterfaceDescriptor()); }
        catch (RemoteException error) { return false; }
    }

    private static Map<String, Object> storeRequest(byte[] raw, String op, String... keys) throws IOException {
        if (raw == null || raw.length == 0 || raw.length > MAX_ENVELOPE) throw new IOException(INVALID);
        for (byte b : raw) if (b == 0) throw new IOException(INVALID);
        Map<String, Object> value = OfflineWorkerSession.readObject(raw);
        java.util.Set<String> expected = new java.util.HashSet<>(Arrays.asList(keys));
        expected.add("protocol");
        expected.add("op");
        require(value.keySet().equals(expected), INVALID);
        require(PROTOCOL.equals(value.get("protocol")) && op.equals(value.get("op")), INVALID);
        return value;
    }

    private static Map<String, Object> sessionRequest(byte[] raw, String... keys) throws IOException {
        if (raw == null || raw.length == 0 || raw.length > MAX_ENVELOPE) throw new IOException(INVALID);
        for (byte b : raw) if (b == 0) throw new IOException(INVALID);
        Map<String, Object> value = OfflineWorkerSession.readObject(raw);
        java.util.Set<String> expected = new java.util.HashSet<>(Arrays.asList(keys));
        expected.add("protocol");
        require(value.keySet().equals(expected), INVALID);
        return value;
    }

    private static Map<String, Object> storeData(byte[] raw, String op, String requestId, String epoch, String bindingHash) throws IOException {
        Map<String, Object> value = OfflineWorkerSession.readObject(raw);
        require(PROTOCOL.equals(value.get("protocol")) && op.equals(value.get("op"))
                && requestId.equals(text(value, "requestId")) && epoch.equals(text(value, "runEpoch"))
                && bindingHash.equals(text(value, "bindingHash")) && Boolean.TRUE.equals(value.get("ok")), MISMATCH);
        return strings(value.get("data"));
    }

    private static byte[] storeRequestEnvelope(String op, String requestId, String epoch, String bindingHash, Map<String, Object> params) {
        Map<String, Object> value = new LinkedHashMap<>();
        value.put("protocol", PROTOCOL);
        value.put("op", op);
        value.put("requestId", requestId);
        value.put("runEpoch", epoch);
        value.put("bindingHash", bindingHash);
        value.put("params", params);
        return encode(value);
    }

    private static byte[] storeEnvelope(String op, String requestId, String epoch, String bindingHash, boolean ok, Map<String, Object> data) {
        Map<String, Object> value = new LinkedHashMap<>();
        value.put("protocol", PROTOCOL);
        value.put("op", op);
        value.put("requestId", requestId);
        value.put("runEpoch", epoch);
        value.put("bindingHash", bindingHash);
        value.put("ok", ok);
        value.put("data", data);
        return encode(value);
    }

    private static byte[] envelope(String requestId, String epoch, boolean ok, Map<String, Object> data) {
        Map<String, Object> value = new LinkedHashMap<>();
        value.put("protocol", SESSION_PROTOCOL);
        value.put("requestId", requestId);
        value.put("runEpoch", epoch);
        value.put("ok", ok);
        value.put("data", data);
        return encode(value);
    }

    private static byte[] error(String requestId, String epoch, String bindingHash, String code) {
        Map<String, Object> value = new LinkedHashMap<>();
        value.put("protocol", PROTOCOL);
        value.put("op", "error");
        value.put("requestId", requestId);
        value.put("runEpoch", epoch);
        value.put("bindingHash", bindingHash);
        value.put("ok", false);
        value.put("error", fields("code", code));
        return encode(value);
    }

    private static OpenCodeReadReply readFailure(String code) {
        OpenCodeReadReply reply = new OpenCodeReadReply();
        reply.envelope = readError(code);
        reply.messagePage = null;
        return reply;
    }

    private static byte[] sessionError(String requestId, String epoch, String code) {
        Map<String, Object> value = new LinkedHashMap<>();
        value.put("protocol", SESSION_PROTOCOL);
        value.put("requestId", requestId);
        value.put("runEpoch", epoch);
        value.put("ok", false);
        value.put("error", fields("code", code));
        return encode(value);
    }

    private static byte[] readError(String code) {
        Map<String, Object> value = new LinkedHashMap<>();
        value.put("protocol", SESSION_PROTOCOL);
        value.put("requestId", null);
        value.put("runEpoch", null);
        value.put("ok", false);
        value.put("error", fields("code", code));
        return encode(value);
    }

    private static byte[] encode(Map<String, Object> value) {
        byte[] raw = OfflineWorkerSession.canonical(value).getBytes(StandardCharsets.UTF_8);
        if (raw.length > MAX_ENVELOPE) return error(null, null, null, UNAVAILABLE);
        return raw;
    }

    private static Thread daemon(String name, Runnable work) { Thread thread = new Thread(work, name); thread.setDaemon(true); return thread; }
    private static String text(Map<String, Object> value, String key) throws IOException { if (!(value.get(key) instanceof String text)) throw new IOException(INVALID); return text; }
    private static long number(Map<String, Object> value, String key) throws IOException { if (!(value.get(key) instanceof Long)) throw new IOException(INVALID); return (Long) value.get(key); }
    private static boolean uuid(String value) { return value != null && value.matches("[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}"); }
    private static Map<String, Object> strings(Object value) throws IOException { if (!(value instanceof Map<?, ?>)) throw new IOException(INVALID); Map<String, Object> result = new LinkedHashMap<>(); for (Map.Entry<?, ?> entry : ((Map<?, ?>) value).entrySet()) { if (!(entry.getKey() instanceof String key)) throw new IOException(INVALID); result.put(key, entry.getValue()); } return result; }
    private static void keys(Map<String, Object> value, String... names) throws IOException { require(value.keySet().equals(new java.util.HashSet<>(Arrays.asList(names))), INVALID); }
    private static void require(boolean condition, String code) throws IOException { if (!condition) throw new IOException(code); }
}
