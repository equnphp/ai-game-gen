package com.aimeta.gamegen.opencode;

import android.content.Context;
import android.os.Binder;
import android.os.IBinder;
import android.os.Looper;
import android.os.ParcelFileDescriptor;
import android.os.RemoteException;
import android.util.Log;

import com.aimeta.gamegen.opencode.ipc.v1.IOpenCodeOfflineSession;
import com.aimeta.gamegen.opencode.ipc.v1.OpenCodeReadReply;
import com.aimeta.gamegen.opencode.store.v1.IOpenCodeImageStore;
import com.aimeta.gamegen.opencode.store.v1.IOpenCodeStoreControl;
import com.aimeta.gamegen.opencode.store.v1.OpenCodeCheckoutReply;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.Callable;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.FutureTask;
import java.util.concurrent.SynchronousQueue;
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
    private static final ThreadPoolExecutor CONTROL = new ThreadPoolExecutor(0, 1, 30L, TimeUnit.SECONDS,
            new LinkedBlockingQueue<>(1), runnable -> daemon("GameGenOpenCodeStoreControl", runnable),
            new ThreadPoolExecutor.AbortPolicy());
    private static final ThreadPoolExecutor VERIFY = new ThreadPoolExecutor(0, 2, 30L, TimeUnit.SECONDS,
            new SynchronousQueue<>(), runnable -> daemon("GameGenOpenCodeVerify", runnable),
            new ThreadPoolExecutor.AbortPolicy());

    private final Context context;
    private final Map<IBinder, StoreSession> sessions = new ConcurrentHashMap<>();
    private final AtomicReference<StoreSession> active = new AtomicReference<>();
    private final AtomicBoolean verifyBusy = new AtomicBoolean();

    public OfflineStoreControl(Context context) { this.context = context; }

    public IOpenCodeStoreControl binder() { return new Control(); }

    public void closeAll() {
        StoreSession current = active.getAndSet(null);
        if (current != null) current.close();
        for (StoreSession session : sessions.values()) session.close();
        sessions.clear();
    }

    private final class Control extends IOpenCodeStoreControl.Stub {
        @Override public IOpenCodeOfflineSession openSession(IBinder lifetime) {
            if (lifetime == null) return null;
            try {
                if (Looper.myLooper() == Looper.getMainLooper()) return null;
                OfflineServiceAssets assets = OfflineServiceAssets.load(context);
                assets.verifyCaller(context, Binder.getCallingUid());
                StoreSession session = new StoreSession(lifetime);
                sessions.put(session.asBinder(), session);
                try {
                    lifetime.linkToDeath(() -> {
                        session.close();
                        sessions.remove(session.asBinder());
                    }, 0);
                } catch (RemoteException error) {
                    session.close();
                    return null;
                }
                return session;
            } catch (IOException | RuntimeException error) {
                return null;
            }
        }

        @Override public byte[] attach(IOpenCodeOfflineSession session, byte[] request, IOpenCodeImageStore store) {
            int uid = Binder.getCallingUid();
            return control(() -> OfflineStoreControl.this.attach(session, request, store, uid), 2000);
        }

        @Override public byte[] prepareStore(byte[] request) {
            int uid = Binder.getCallingUid();
            return control(() -> prepare(request, uid), 15000);
        }

        @Override public byte[] verifyImage(byte[] request, ParcelFileDescriptor image) {
            int uid = Binder.getCallingUid();
            return verification(() -> verify(request, image, uid), 15000);
        }

        @Override public byte[] detach(byte[] request) {
            int uid = Binder.getCallingUid();
            return control(() -> OfflineStoreControl.this.detach(request, uid), 2000);
        }
    }

    private byte[] attach(IOpenCodeOfflineSession session, byte[] raw, IOpenCodeImageStore store, int uid) throws IOException {
        StoreSession current = session instanceof StoreSession ? (StoreSession) session : null;
        if (current == null || current != active.get() || store == null) throw new IOException(MISMATCH);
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
                && "sha256:047859b9e2c1af670946296d08b073d2c134f99a537a0a4ecc1c73fc44e1e763".equals(text(params, "policyHash"))
                && text(params, "challenge").matches("[0-9a-f]{64}"), SCOPE);
        require(store.asBinder() != null && callbackDescriptor(store), MISMATCH);
        byte[] confirm = storeRequestEnvelope("confirm", requestId, epoch, bindingHash, new LinkedHashMap<>(params));
        Map<String, Object> data;
        try { data = storeData(store.confirm(confirm), "confirm", requestId, epoch, bindingHash); }
        catch (RemoteException error) { throw new IOException(UNAVAILABLE, error); }
        require(Boolean.TRUE.equals(data.get("accepted")) && text(params, "challenge").equals(text(data, "challenge")), MISMATCH);
        current.attached = true;
        current.callback = store;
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
        require(expectedHash.equals(requestHash), SCOPE);
        if ("initStore".equals(task)) {
            current.checkout(task, "write", requestHash, null, requestId);
            OfflineWorkerSession.WorkerReply reply = current.worker.call("initStore", requestId, bindingHash,
                    current.stableBinding, "0", null, workerParams, new byte[0], deadline());
            require(current.assets.migrationsHash.equals(text(reply.data, "toMigrationsHash")) && reply.body.length >= 512, MISMATCH);
            current.publishCandidate(null, reply.body, task, requestId);
            current.release("finish", null, requestId);
            return storeEnvelope("prepareStore", requestId, epoch, bindingHash, true,
                    Map.of("task", task, "head", Map.of("generation", current.headGeneration, "imageHash", current.headHash),
                            "migrationsHash", current.assets.migrationsHash));
        }
        OpenCodeCheckoutReply checkout = current.checkout(task, "read", requestHash, null, requestId);
        OfflineWorkerSession.WorkerReply reply = current.worker.call("verifyStore", requestId, bindingHash,
                current.stableBinding, current.headGeneration, current.headHash, workerParams, current.headImage, deadline());
        require(Boolean.TRUE.equals(reply.data.get("storeValid"))
                && current.assets.migrationsHash.equals(text(reply.data, "migrationsHash")), MISMATCH);
        current.release("read_complete", null, requestId);
        return storeEnvelope("prepareStore", requestId, epoch, bindingHash, true,
                Map.of("task", task, "head", Map.of("generation", current.headGeneration, "imageHash", current.headHash),
                        "migrationsHash", current.assets.migrationsHash));
    }

    private byte[] verify(byte[] raw, ParcelFileDescriptor image, int uid) throws IOException {
        StoreSession current = active.get();
        if (current == null || !current.attached || image == null) throw new IOException(STALE);
        current.assets.verifyCaller(context, uid);
        Map<String, Object> value = storeRequest(raw, "verifyImage", "requestId", "runEpoch", "bindingHash", "params");
        String requestId = text(value, "requestId");
        String epoch = text(value, "runEpoch");
        String bindingHash = text(value, "bindingHash");
        Map<String, Object> params = strings(value.get("params"));
        keys(params, "ticket", "phase", "verifyId", "generation", "imageHash", "migrationsHash", "createReceipt", "bytes");
        require(current.epoch.equals(epoch) && current.bindingHash.equals(bindingHash)
                && current.ticket.equals(params.get("ticket"))
                && current.candidateGeneration != null && current.candidateGeneration.equals(text(params, "generation"))
                && current.candidateHash.equals(text(params, "imageHash"))
                && current.assets.migrationsHash.equals(text(params, "migrationsHash"))
                && java.util.Objects.equals(current.candidateReceipt, params.get("createReceipt"))
                && current.candidateBytes == number(params, "bytes"), SCOPE);
        String phase = text(params, "phase");
        if ("candidate".equals(phase)) require(current.verificationPhase == null, CONFLICT);
        else if ("committed".equals(phase)) require("candidate".equals(current.verificationPhase), CONFLICT);
        else throw new IOException(INVALID);
        byte[] bytes = readImage(image, current.candidateBytes);
        require(current.candidateHash.equals(OfflineWorkerSession.digest(bytes)), MISMATCH);
        Map<String, Object> workerParams = new LinkedHashMap<>();
        workerParams.put("dbBinding", current.dbBinding);
        workerParams.put("migrationsHash", current.assets.migrationsHash);
        OfflineWorkerSession.WorkerReply reply = current.worker.call("verifyStore", requestId, bindingHash,
                current.stableBinding, current.candidateGeneration, current.candidateHash, workerParams, bytes, deadline());
        require(Boolean.TRUE.equals(reply.data.get("storeValid"))
                && current.assets.migrationsHash.equals(text(reply.data, "migrationsHash")), MISMATCH);
        if ("committed".equals(phase) && current.candidateReceipt != null) {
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
        require(current.epoch.equals(epoch) && current.bindingHash.equals(bindingHash), SCOPE);
        current.close();
        return storeEnvelope("detach", requestId, epoch, bindingHash, true, Map.of("detached", true));
    }

    private final class StoreSession extends IOpenCodeOfflineSession.Stub {
        final IBinder lifetime;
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
        String verificationPhase;

        StoreSession(IBinder lifetime) { this.lifetime = lifetime; }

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
            return controlRead(() -> read(request, uid), 15000);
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
            close();
            String epoch = UUID.randomUUID().toString();
            currentEpoch = epoch;
            OfflineWorkerSession started = loaded.startWorker(context, principal, project, store, epoch, deadline());
            this.assets = loaded;
            this.worker = started;
            this.epoch = epoch;
            this.handshakeId = requestId;
            this.principal = principal;
            this.project = project;
            this.store = store;
            this.bindingHash = loaded.bindingHash(principal, project, store);
            this.stableBinding = loaded.stableBinding(principal, project, store);
            this.dbBinding = loaded.dbBinding(principal, project, store);
            this.attached = false;
            this.closed = false;
            this.headGeneration = "0";
            this.headHash = null;
            this.headImage = null;
            active.set(this);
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
            require(!closed && epoch.equals(this.epoch), STALE);
            assets.verifyCaller(context, uid);
            Map<String, Object> data = worker.health(requestId, deadline());
            Map<String, Object> projected = new LinkedHashMap<>();
            projected.put("healthy", true);
            projected.put("version", "1.3.14");
            require(Boolean.TRUE.equals(data.get("healthy")) && "1.3.14".equals(data.get("openCodeVersion")), MISMATCH);
            return envelope(requestId, epoch, true, projected);
        }

        private byte[] create(byte[] raw, int uid) throws IOException {
            require(attached && headImage != null, UNAVAILABLE);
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
            OfflineWorkerSession.WorkerReply reply = worker.call("createSession", requestId, bindingHash,
                    stableBinding, headGeneration, headHash, params, headImage, deadline());
            String upstream = text(reply.data, "upstreamSessionId");
            String outcome = text(reply.data, "outcome");
            if ("created".equals(outcome)) {
                String original = OfflineWorkerSession.digest(OfflineWorkerSession.canonical(Arrays.asList(
                        stableBinding, requestId, local)).getBytes(StandardCharsets.UTF_8));
                Map<String, Object> receipt = new LinkedHashMap<>();
                receipt.put("localSessionId", local);
                receipt.put("upstreamSessionId", upstream);
                receipt.put("originalRequestHash", original);
                // 创建写票使用原始创建摘要 H([stableBinding, requestId, localSessionId])，与发布收据一致。
                checkout("createSession", "write", original, local, requestId);
                publishCandidate(receipt, reply.body, "createSession", requestId);
                release("finish", null, requestId);
            } else require("existing".equals(outcome), MISMATCH);
            Map<String, Object> data = new LinkedHashMap<>();
            data.put("localSessionId", local);
            data.put("upstreamSessionId", upstream);
            return envelope(requestId, epoch, true, data);
        }

        private OpenCodeReadReply read(byte[] raw, int uid) throws IOException {
            require(attached && headImage != null, UNAVAILABLE);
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
            require(upstream.equals(text(reply.data, "upstreamSessionId")), SCOPE);
            release("read_complete", null, requestId);
            OpenCodeReadReply response = new OpenCodeReadReply();
            Map<String, Object> data = new LinkedHashMap<>();
            data.put("localSessionId", local);
            data.put("upstreamSessionId", upstream);
            if (reply.body.length <= MAX_PAGE) {
                data.put("page", Map.of("mode", "inline", "messages", OfflineWorkerSession.readArray(reply.body)));
                response.envelope = envelope(requestId, epoch, true, data);
                response.messagePage = null;
            } else {
                Map<String, Object> page = new LinkedHashMap<>();
                page.put("mode", "pipe");
                page.put("bytes", reply.body.length);
                page.put("sha256", OfflineWorkerSession.digest(reply.body));
                data.put("page", page);
                response.envelope = envelope(requestId, epoch, true, data);
                response.messagePage = pipe(reply.body);
            }
            return response;
        }

        private byte[] status(byte[] raw, int uid) throws IOException {
            require(attached && headImage != null, UNAVAILABLE);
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
            Map<String, Object> data = storeData(reply.envelope, "checkout", requestId, epoch, bindingHash);
            ticket = strings(data.get("ticket"));
            String generation = text(data, "generation");
            String returnedHash = data.get("sha256") == null ? null : text(data, "sha256");
            long bytes = number(data, "bytes");
            require(assets.migrationsHash.equals(text(data, "migrationsHash"))
                    && workerHash.equals(text(data, "workerRequestHash")), CONFLICT);
            if ("initStore".equals(task)) {
                require("0".equals(generation) && returnedHash == null && bytes == 0 && reply.image == null, CONFLICT);
                headGeneration = "0";
                headHash = null;
                headImage = null;
            } else {
                require(generation.matches("[1-9][0-9]{0,18}") && returnedHash != null
                        && bytes >= 512 && bytes <= MAX_IMAGE && reply.image != null, CONFLICT);
                byte[] image = readImage(reply.image, (int) bytes);
                require(returnedHash.equals(OfflineWorkerSession.digest(image)), MISMATCH);
                headGeneration = generation;
                headHash = returnedHash;
                headImage = image;
            }
            return reply;
        }

        private void publishCandidate(Map<String, Object> receipt, byte[] image, String task, String requestId) throws IOException {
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
            try { data = storeData(callback.publish(raw, pipe(image)), "publish", requestId, epoch, bindingHash); }
            catch (RemoteException error) { throw new IOException(UNAVAILABLE, error); }
            require(candidateGeneration.equals(text(data, "generation")) && hash.equals(text(data, "imageHash"))
                    && java.util.Objects.equals(data.get("createReceipt"), receipt), MISMATCH);
            headGeneration = candidateGeneration;
            headHash = hash;
            headImage = image;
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

        void close() {
            if (closed) return;
            closed = true;
            attached = false;
            active.compareAndSet(this, null);
            if (worker != null) worker.close();
        }
    }

    private interface StoreCall { byte[] run() throws IOException; }

    private static final class StoreFailure extends IOException {
        final byte[] envelope;
        StoreFailure(byte[] envelope) { this.envelope = envelope; }
    }

    private byte[] control(StoreCall call, int timeoutMillis) {
        if (Looper.myLooper() == Looper.getMainLooper()) return error(null, null, null, INVALID);
        FutureTask<byte[]> task = new FutureTask<>(() -> {
            try { return call.run(); }
            catch (StoreFailure failure) { return failure.envelope; }
            catch (IOException failure) { Log.w("OpenCodeStore", "control failure=" + failure.getMessage()); abort(); return error(null, null, null, failure.getMessage()); }
            catch (RuntimeException failure) { abort(); return error(null, null, null, UNAVAILABLE); }
        });
        try {
            CONTROL.execute(task);
            return task.get(timeoutMillis, TimeUnit.MILLISECONDS);
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            return error(null, null, null, UNAVAILABLE);
        } catch (java.util.concurrent.RejectedExecutionException error) {
            return error(null, null, null, BUSY);
        } catch (ExecutionException error) {
            return error(null, null, null, UNAVAILABLE);
        } catch (TimeoutException error) {
            task.cancel(true);
            StoreSession session = active.getAndSet(null);
            if (session != null) session.close();
            return error(null, null, null, TIMEOUT);
        } finally {
        }
    }

    private OpenCodeReadReply controlRead(java.util.concurrent.Callable<OpenCodeReadReply> call, int timeoutMillis) {
        OpenCodeReadReply failureReply = new OpenCodeReadReply();
        failureReply.envelope = readError(INVALID);
        failureReply.messagePage = null;
        if (Looper.myLooper() == Looper.getMainLooper()) return failureReply;
        FutureTask<OpenCodeReadReply> task = new FutureTask<>(() -> {
            try { return call.call(); }
            catch (IOException failure) { abort(); return readFailure(failure.getMessage()); }
            catch (RuntimeException failure) { abort(); return readFailure(UNAVAILABLE); }
        });
        try {
            CONTROL.execute(task);
            return task.get(timeoutMillis, TimeUnit.MILLISECONDS);
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            return readFailure(UNAVAILABLE);
        } catch (java.util.concurrent.RejectedExecutionException error) {
            return readFailure(BUSY);
        } catch (ExecutionException error) {
            return readFailure(UNAVAILABLE);
        } catch (TimeoutException error) {
            task.cancel(true);
            StoreSession session = active.getAndSet(null);
            if (session != null) session.close();
            return readFailure(TIMEOUT);
        } finally {
        }
    }

    private void abort() {
        StoreSession current = active.getAndSet(null);
        if (current != null) current.close();
    }

    private byte[] sessionControl(StoreSession session, StoreCall call, int timeoutMillis) {
        if (Looper.myLooper() == Looper.getMainLooper()) return sessionError(null, null, INVALID);
        FutureTask<byte[]> task = new FutureTask<>(() -> {
            try { return call.run(); }
            catch (IOException failure) { return sessionError(session.currentRequestId, session.currentEpoch, failure.getMessage()); }
            catch (RuntimeException failure) { return sessionError(session.currentRequestId, session.currentEpoch, UNAVAILABLE); }
        });
        try {
            CONTROL.execute(task);
            return task.get(timeoutMillis, TimeUnit.MILLISECONDS);
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            return sessionError(session.currentRequestId, session.currentEpoch, UNAVAILABLE);
        } catch (java.util.concurrent.RejectedExecutionException error) {
            return sessionError(session.currentRequestId, session.currentEpoch, BUSY);
        } catch (ExecutionException error) {
            return sessionError(session.currentRequestId, session.currentEpoch, UNAVAILABLE);
        } catch (TimeoutException error) {
            task.cancel(true);
            session.close();
            return sessionError(session.currentRequestId, session.currentEpoch, TIMEOUT);
        }
    }

    private byte[] verification(StoreCall call, int timeoutMillis) {
        if (Looper.myLooper() == Looper.getMainLooper()) return error(null, null, null, INVALID);
        if (!verifyBusy.compareAndSet(false, true)) return error(null, null, null, BUSY);
        FutureTask<byte[]> task = new FutureTask<>(() -> {
            try { return call.run(); }
            catch (StoreFailure failure) { return failure.envelope; }
            catch (IOException failure) { Log.w("OpenCodeStore", "control failure=" + failure.getMessage()); abort(); return error(null, null, null, failure.getMessage()); }
            catch (RuntimeException failure) { abort(); return error(null, null, null, UNAVAILABLE); }
        });
        try {
            VERIFY.execute(task);
            return task.get(timeoutMillis, TimeUnit.MILLISECONDS);
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            return error(null, null, null, UNAVAILABLE);
        } catch (java.util.concurrent.RejectedExecutionException error) {
            return error(null, null, null, BUSY);
        } catch (ExecutionException error) {
            return error(null, null, null, UNAVAILABLE);
        } catch (TimeoutException error) {
            task.cancel(true);
            return error(null, null, null, TIMEOUT);
        } finally {
            verifyBusy.set(false);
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
        value.put("error", Map.of("code", code));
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
        value.put("error", Map.of("code", code));
        return encode(value);
    }

    private static byte[] readError(String code) {
        Map<String, Object> value = new LinkedHashMap<>();
        value.put("protocol", SESSION_PROTOCOL);
        value.put("requestId", null);
        value.put("runEpoch", null);
        value.put("ok", false);
        value.put("error", Map.of("code", code));
        return encode(value);
    }

    private static byte[] encode(Map<String, Object> value) {
        byte[] raw = OfflineWorkerSession.canonical(value).getBytes(StandardCharsets.UTF_8);
        if (raw.length > MAX_ENVELOPE) return error(null, null, null, UNAVAILABLE);
        return raw;
    }

    private static byte[] readImage(ParcelFileDescriptor fd, int expected) throws IOException {
        try (InputStream input = new ParcelFileDescriptor.AutoCloseInputStream(fd)) {
            ByteArrayOutputStream output = new ByteArrayOutputStream();
            byte[] buffer = new byte[8192];
            for (int count; (count = input.read(buffer)) > 0; ) {
                if (output.size() + count > expected) throw new IOException(LIMIT);
                output.write(buffer, 0, count);
            }
            if (output.size() != expected) throw new IOException(MISMATCH);
            return output.toByteArray();
        }
    }

    private static ParcelFileDescriptor pipe(byte[] bytes) throws IOException {
        try {
            ParcelFileDescriptor[] pipe = ParcelFileDescriptor.createPipe();
            Thread writer = daemon("GameGenOpenCodePipe", () -> {
                try (var output = new ParcelFileDescriptor.AutoCloseOutputStream(pipe[1])) {
                    output.write(bytes);
                } catch (IOException ignored) {
                    // 消费者失败时会关闭管道，生产者不重试。
                }
            });
            writer.start();
            return pipe[0];
        } catch (IOException error) {
            throw new IOException(UNAVAILABLE, error);
        }
    }

    private static long deadline() { return System.nanoTime() + TimeUnit.SECONDS.toNanos(20); }
    private static Thread daemon(String name, Runnable work) { Thread thread = new Thread(work, name); thread.setDaemon(true); return thread; }
    private static String text(Map<String, Object> value, String key) throws IOException { if (!(value.get(key) instanceof String text)) throw new IOException(INVALID); return text; }
    private static long number(Map<String, Object> value, String key) throws IOException { if (!(value.get(key) instanceof Long)) throw new IOException(INVALID); return (Long) value.get(key); }
    private static boolean uuid(String value) { return value != null && value.matches("[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}"); }
    private static Map<String, Object> strings(Object value) throws IOException { if (!(value instanceof Map<?, ?>)) throw new IOException(INVALID); Map<String, Object> result = new LinkedHashMap<>(); for (Map.Entry<?, ?> entry : ((Map<?, ?>) value).entrySet()) { if (!(entry.getKey() instanceof String key)) throw new IOException(INVALID); result.put(key, entry.getValue()); } return result; }
    private static void keys(Map<String, Object> value, String... names) throws IOException { require(value.keySet().equals(new java.util.HashSet<>(Arrays.asList(names))), INVALID); }
    private static void require(boolean condition, String code) throws IOException { if (!condition) throw new IOException(code); }
}