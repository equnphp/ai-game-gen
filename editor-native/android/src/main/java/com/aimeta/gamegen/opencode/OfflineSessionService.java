package com.aimeta.gamegen.opencode;

import android.app.Service;
import android.content.Intent;
import android.os.Binder;
import android.os.IBinder;
import android.os.Looper;
import android.os.RemoteException;

import com.aimeta.gamegen.opencode.ipc.v1.IOpenCodeOfflineSession;
import com.aimeta.gamegen.opencode.ipc.v1.OpenCodeReadReply;
import com.aimeta.gamegen.opencode.store.v1.IOpenCodeStoreControl;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.Callable;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.FutureTask;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

/** 预置 OpenCode 的隔离 Binder 入口；每次握手都启动并验证真实 worker。 */
public final class OfflineSessionService extends Service {
    private static final String PROTOCOL = "gg-android-opencode-offline-session/1";
    private static final int MAX_ENVELOPE = 32768;
    private static final String INVALID = "OPENCODE_IPC_INVALID_REQUEST";
    private static final String MISMATCH = "OPENCODE_IPC_IDENTITY_MISMATCH";
    private static final String UNAVAILABLE = "OPENCODE_IPC_UNAVAILABLE";
    private static final String BUSY = "OPENCODE_IPC_BUSY";
    private static final String TIMEOUT = "OPENCODE_IPC_TIMEOUT";
    private static final String STALE = "OPENCODE_IPC_STALE_EPOCH";
    private static final AtomicBoolean IN_FLIGHT = new AtomicBoolean();
    private static final AtomicReference<Connection> CONNECTION = new AtomicReference<>();
    private static final java.util.concurrent.ThreadPoolExecutor WORKER =
            new java.util.concurrent.ThreadPoolExecutor(0, 1, 30L, TimeUnit.SECONDS,
                    new java.util.concurrent.SynchronousQueue<>(), runnable -> {
                        Thread thread = new Thread(runnable, "GameGenOpenCodeService");
                        thread.setDaemon(true);
                        return thread;
                    }, new java.util.concurrent.ThreadPoolExecutor.AbortPolicy());

    private final IOpenCodeOfflineSession.Stub session = new IOpenCodeOfflineSession.Stub() {
        @Override public byte[] handshake(byte[] request) {
            int uid = Binder.getCallingUid();
            return call(uid, 15_000, () -> performHandshake(uid, request));
        }
        @Override public byte[] health(byte[] request) {
            int uid = Binder.getCallingUid();
            return call(uid, 2_000, () -> performHealth(uid, request));
        }
        @Override public byte[] createSession(byte[] request) {
            return unsupported(request);
        }
        @Override public OpenCodeReadReply readSession(byte[] request) {
            OpenCodeReadReply reply = new OpenCodeReadReply();
            reply.envelope = unsupported(request);
            reply.messagePage = null;
            return reply;
        }
        @Override public byte[] getCreateStatus(byte[] request) {
            return unsupported(request);
        }
    };

    private OfflineStoreControl storeControl;
    private OfflineTurnControl turnControl;

    @Override public IBinder onBind(Intent intent) {
        if (intent == null) return null;
        String action = intent.getAction();
        if (IOpenCodeOfflineSession.class.getName().equals(action)) return session;
        // 同一隔离服务内复用存储槽和握手代次，禁止另起 worker 绕过 attach。
        if ("com.aimeta.gamegen.opencode.action.BIND_TURN_V1".equals(action)) {
            if (storeControl == null) storeControl = new OfflineStoreControl(this);
            if (turnControl == null) turnControl = new OfflineTurnControl(storeControl);
            return turnControl;
        }
        if (IOpenCodeStoreControl.class.getName().equals(action)
                || "com.aimeta.gamegen.opencode.action.BIND_STORE_V1".equals(action)) {
            if (storeControl == null) storeControl = new OfflineStoreControl(this);
            return storeControl.binder().asBinder();
        }
        return null;
    }

    private byte[] performHandshake(int uid, byte[] request) throws IOException {
        Map<String, Object> value = request(request, "protocol", "requestId", "nonce", "localPrincipalId",
                "projectId", "serviceStoreId", "expected");
        String requestId = text(value, "requestId");
        String nonce = text(value, "nonce");
        String principal = text(value, "localPrincipalId");
        String project = text(value, "projectId");
        String store = text(value, "serviceStoreId");

        require(PROTOCOL.equals(value.get("protocol")) && uuid(requestId) && uuid(principal) && uuid(project)
                && uuid(store) && nonce.matches("[0-9a-f]{64}"), INVALID);
        OfflineServiceAssets assets = OfflineServiceAssets.load(this);
        assets.verifyCaller(this, uid);
        Map<String, Object> expected = strings(value.get("expected"));
        require(assets.binding.equals(expected), MISMATCH);
        Connection previous = CONNECTION.getAndSet(null);
        if (previous != null) previous.close();
        String epoch = UUID.randomUUID().toString();
        OfflineWorkerSession worker = assets.startWorker(this, principal, project, store, epoch,
                System.nanoTime() + TimeUnit.SECONDS.toNanos(15));
        Connection connection = new Connection(assets, worker, epoch, principal, project, store);
        if (!CONNECTION.compareAndSet(null, connection)) {
            connection.close();
            throw new IOException(BUSY);
        }
        Map<String, Object> data = new LinkedHashMap<>();
        data.put("nonce", nonce);
        data.put("binding", expected);
        return envelope(requestId, epoch, true, data);
    }

    private byte[] performHealth(int uid, byte[] request) throws IOException {
        String requestId = null;
        String epoch = null;
        try {
            Map<String, Object> value = request(request, "protocol", "requestId", "runEpoch");
            requestId = text(value, "requestId");
            epoch = text(value, "runEpoch");
            require(PROTOCOL.equals(value.get("protocol")) && uuid(requestId) && uuid(epoch), INVALID);
            Connection connection = CONNECTION.get();
            if (connection == null || !connection.epoch.equals(epoch)) throw new IOException(STALE);
            connection.assets.verifyCaller(this, uid);
            Map<String, Object> data = connection.worker.health(requestId, System.nanoTime() + TimeUnit.SECONDS.toNanos(2));
            Map<String, Object> projected = new LinkedHashMap<>();
            projected.put("healthy", true);
            projected.put("version", "1.3.14");
            if (!Boolean.TRUE.equals(data.get("healthy")) || !"1.3.14".equals(data.get("openCodeVersion"))) {
                throw new IOException(MISMATCH);
            }
            return envelope(requestId, epoch, true, projected);
        } catch (IOException error) {
            // 已通过结构校验的作用域错误按合同回显三项，未验身份前仍使用 null。
            throw new ScopedFailure(requestId, epoch, error.getMessage(), error);
        }
    }

    private byte[] unsupported(byte[] request) {
        // 存储服务端尚未接入；五方法中的三个持久事务明确失败，不能返回假回执。
        String requestId = null;
        String epoch = null;
        try {
            Map<String, Object> value = request(request, "protocol", "requestId", "runEpoch");
            requestId = text(value, "requestId");
            epoch = text(value, "runEpoch");
        } catch (IOException ignored) {
            // 解析失败时身份字段保持 null。
        }
        return error(requestId, epoch, UNAVAILABLE);
    }

    private static byte[] call(int uid, int timeoutMillis, Callable<byte[]> action) {
        if (Looper.myLooper() == Looper.getMainLooper()) return error(null, null, INVALID);
        if (!IN_FLIGHT.compareAndSet(false, true)) return error(null, null, BUSY);
        FutureTask<byte[]> task = new FutureTask<>(() -> {
            try {
                return action.call();
            } catch (ScopedFailure error) {
                return error(error.requestId, error.epoch, error.getCode());
            } catch (IOException error) {
                String code = error.getMessage();
                if (code == null || !Arrays.asList(INVALID, MISMATCH, UNAVAILABLE, BUSY, TIMEOUT, STALE,
                        "OPENCODE_IPC_SCOPE_MISMATCH", "OPENCODE_IPC_NOT_FOUND", "OPENCODE_IPC_CONFLICT",
                        "OPENCODE_IPC_LIMIT").contains(code)) code = UNAVAILABLE;
                return error(null, null, code);
            } catch (RuntimeException error) {
                return error(null, null, UNAVAILABLE);
            }
        });
        long deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(timeoutMillis);
        try {
            WORKER.execute(task);
            return task.get(Math.max(0L, deadline - System.nanoTime()), TimeUnit.NANOSECONDS);
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            closeConnection();
            return error(null, null, UNAVAILABLE);
        } catch (ExecutionException error) {
            closeConnection();
            return error(null, null, UNAVAILABLE);
        } catch (java.util.concurrent.TimeoutException error) {
            task.cancel(true);
            closeConnection();
            return error(null, null, TIMEOUT);
        } finally {
            IN_FLIGHT.set(false);
        }
    }

    private static Map<String, Object> request(byte[] raw, String... keys) throws IOException {
        if (raw == null || raw.length == 0 || raw.length > MAX_ENVELOPE) throw new IOException(INVALID);
        for (byte b : raw) if (b == 0) throw new IOException(INVALID);
        Map<String, Object> value = OfflineWorkerSession.readObject(raw);
        require(value.keySet().equals(new java.util.HashSet<>(Arrays.asList(keys))), INVALID);
        return value;
    }

    private static byte[] envelope(String requestId, String epoch, boolean ok, Map<String, Object> data) {
        Map<String, Object> value = new LinkedHashMap<>();
        value.put("protocol", PROTOCOL);
        value.put("requestId", requestId);
        value.put("runEpoch", epoch);
        value.put("ok", ok);
        value.put("data", data);
        return encode(value);
    }

    private static byte[] error(String requestId, String epoch, String code) {
        Map<String, Object> value = new LinkedHashMap<>();
        value.put("protocol", PROTOCOL);
        value.put("requestId", requestId);
        value.put("runEpoch", epoch);
        value.put("ok", false);
        Map<String, Object> error = new LinkedHashMap<>();
        error.put("code", code);
        value.put("error", error);
        return encode(value);
    }

    private static byte[] encode(Map<String, Object> value) {
        byte[] raw = OfflineWorkerSession.canonical(value).getBytes(StandardCharsets.UTF_8);
        if (raw.length > MAX_ENVELOPE) return error(null, null, UNAVAILABLE);
        return raw;
    }

    private static String text(Map<String, Object> value, String key) throws IOException {
        if (!(value.get(key) instanceof String text)) throw new IOException(INVALID);
        return text;
    }
    private static boolean uuid(String value) {
        return value != null && value.matches("[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}");
    }
    private static Map<String, Object> strings(Object value) throws IOException {
        if (!(value instanceof Map<?, ?>)) throw new IOException(INVALID);
        Map<String, Object> result = new LinkedHashMap<>();
        for (Map.Entry<?, ?> entry : ((Map<?, ?>) value).entrySet()) {
            if (!(entry.getKey() instanceof String key)) throw new IOException(INVALID);
            result.put(key, entry.getValue());
        }
        return result;
    }
    private static void require(boolean condition, String code) throws IOException { if (!condition) throw new IOException(code); }
    private static void closeConnection() { Connection connection = CONNECTION.getAndSet(null); if (connection != null) connection.close(); }

    @Override public boolean onUnbind(Intent intent) {
        closeConnection();
        return true;
    }
    @Override public void onDestroy() {
        closeConnection();
        if (turnControl != null) turnControl.close();
        if (storeControl != null) storeControl.closeAll();
        WORKER.shutdownNow();
        super.onDestroy();
    }

    private static final class ScopedFailure extends IOException {
        final String requestId;
        final String epoch;
        ScopedFailure(String requestId, String epoch, String code, IOException cause) {
            super(code, cause);
            this.requestId = requestId;
            this.epoch = epoch;
        }
        String getCode() { return getMessage(); }
    }

    private static final class Connection {
        final OfflineServiceAssets assets;
        final OfflineWorkerSession worker;
        final String epoch;
        final String principal;
        final String project;
        final String store;
        Connection(OfflineServiceAssets assets, OfflineWorkerSession worker, String epoch,
                String principal, String project, String store) {
            this.assets = assets;
            this.worker = worker;
            this.epoch = epoch;
            this.principal = principal;
            this.project = project;
            this.store = store;
        }
        void close() { worker.close(); }
    }
}
