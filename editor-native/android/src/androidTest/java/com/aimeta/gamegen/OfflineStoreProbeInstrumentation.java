package com.aimeta.gamegen;

import android.app.Instrumentation;
import android.os.Bundle;
import android.os.Looper;
import android.os.ParcelFileDescriptor;

import com.aimeta.gamegen.opencode.OfflineWorkerSession;
import com.aimeta.gamegen.opencode.ipc.v1.OpenCodeReadReply;
import com.aimeta.gamegen.opencode.store.v1.IOpenCodeImageStore;
import com.aimeta.gamegen.opencode.store.v1.OpenCodeCheckoutReply;

import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.atomic.AtomicReference;

/** 目标应用进程内的完整存储闭环探针。 */
public final class OfflineStoreProbeInstrumentation extends Instrumentation {
    private static final String SESSION = "gg-android-opencode-offline-session/1";
    private static final String STORE = "gg-android-opencode-store-binder/1";

    @Override public void onCreate(Bundle arguments) { super.onCreate(arguments); start(); }

    @Override public void onStart() {
        Bundle result = new Bundle();
        AtomicReference<Throwable> failure = new AtomicReference<>();
        Thread worker = new Thread(() -> {
            OpenCodeBinderClient client = null;
            try {
                if (Looper.myLooper() == Looper.getMainLooper()) throw new IllegalStateException("probe on main");
                JSONObject installation = json(getTargetContext(), "opencode/installation.json");
                JSONObject installed = installation.getJSONObject("installed");
                JSONObject binding = installed.getJSONObject("binding");
                String principal = "01a1d8ab-37ad-4652-a9b5-5ab0d0ef7a7f";
                String project = "01a1d8ab-37ad-4652-a9b5-5ab0d0ef7a80";
                String store = "01a1d8ab-37ad-4652-a9b5-5ab0d0ef7a81";
                String bindingHash = OfflineWorkerSession.digest(OfflineWorkerSession.canonical(Arrays.asList(
                        "gg-opencode-android-store/1", principal, project, store, binding.getString("componentId"),
                        binding.getString("generation"), binding.getString("runtimeBuild"))).getBytes(StandardCharsets.UTF_8));
                client = OpenCodeBinderClient.connectStore(getTargetContext(), "com.aimeta.gamegen",
                        "com.aimeta.gamegen.opencode.OfflineSessionService", installed.getString("signerSha256"),
                        installation.getString("runtimeFilename"), installed.getString("runtimeArtifactSha256"), 15000);
                String handshakeId = UUID.randomUUID().toString();
                JSONObject handshake = new JSONObject();
                handshake.put("protocol", SESSION);
                handshake.put("requestId", handshakeId);
                byte[] nonce = new byte[32];
                new SecureRandom().nextBytes(nonce);
                StringBuilder hex = new StringBuilder();
                for (byte b : nonce) hex.append(String.format("%02x", b & 255));
                handshake.put("nonce", hex.toString());
                handshake.put("localPrincipalId", principal);
                handshake.put("projectId", project);
                handshake.put("serviceStoreId", store);
                handshake.put("expected", binding);
                JSONObject handshakeReply = reply(client.call(0, handshake.toString().getBytes(StandardCharsets.UTF_8), 2000));
                require(handshakeReply.getBoolean("ok"), "handshake rejected " + handshakeReply);
                String epoch = handshakeReply.getString("runEpoch");
                StoreCallback callback = new StoreCallback(client, bindingHash, handshakeId,
                        installation.getJSONObject("technical").getString("closureHash"),
                        installation.getJSONObject("technical").getString("migrationsHash"), epoch);
                JSONObject attach = new JSONObject();
                attach.put("protocol", STORE);
                attach.put("op", "attach");
                attach.put("requestId", UUID.randomUUID().toString());
                attach.put("runEpoch", epoch);
                attach.put("bindingHash", bindingHash);
                JSONObject attachParams = new JSONObject();
                attachParams.put("handshakeId", handshakeId);
                attachParams.put("challenge", callback.challenge);
                attachParams.put("policyHash", "sha256:047859b9e2c1af670946296d08b073d2c134f99a537a0a4ecc1c73fc44e1e763");
                attachParams.put("closureHash", callback.closureHash);
                attachParams.put("migrationsHash", callback.migrationsHash);
                attach.put("params", attachParams);
                JSONObject attached = new JSONObject(new String(client.attach(attach.toString().getBytes(StandardCharsets.UTF_8), callback, 2000), StandardCharsets.UTF_8));
                require(attached.getBoolean("ok"), "attach rejected " + attached);
                callback.dbBinding = dbBinding(binding, principal, project, store);
                JSONObject initParams = new JSONObject();
                // 显式转换嵌套对象，避免 Android JSONObject 把 Map 序列化成 Java 字符串。
                initParams.put("dbBinding", new JSONObject(callback.dbBinding));
                initParams.put("toMigrationsHash", callback.migrationsHash);
                String initHash = hash("initStore", bindingHash, initParams);
                JSONObject prepare = storeRequest("prepareStore", UUID.randomUUID().toString(), epoch, bindingHash,
                        "task", "initStore", "requestHash", initHash);
                JSONObject prepared = new JSONObject(new String(client.prepareStore(prepare.toString().getBytes(StandardCharsets.UTF_8), 15000), StandardCharsets.UTF_8));
                require(prepared.getBoolean("ok"), "initStore rejected " + prepared);
                JSONObject head = prepared.getJSONObject("data").getJSONObject("head");
                require(head.getString("generation").equals("1") && callback.committedImage != null, "initStore head mismatch");
                String local = UUID.randomUUID().toString();
                JSONObject create = new JSONObject();
                create.put("protocol", SESSION);
                create.put("requestId", UUID.randomUUID().toString());
                create.put("runEpoch", epoch);
                create.put("localSessionId", local);
                JSONObject created = reply(client.call(2, create.toString().getBytes(StandardCharsets.UTF_8), 15000));
                require(created.getBoolean("ok"), "create rejected " + created);
                String upstream = created.getJSONObject("data").getString("upstreamSessionId");
                JSONObject read = new JSONObject();
                read.put("protocol", SESSION);
                read.put("requestId", UUID.randomUUID().toString());
                read.put("runEpoch", epoch);
                read.put("localSessionId", local);
                read.put("upstreamSessionId", upstream);
                read.put("limit", 100);
                JSONObject readResult = reply(client.call(3, read.toString().getBytes(StandardCharsets.UTF_8), 15000));
                require(readResult.getBoolean("ok") && readResult.getJSONObject("data").getJSONObject("page").getString("mode").equals("inline"), "read rejected " + readResult);
                JSONObject status = new JSONObject();
                status.put("protocol", SESSION);
                status.put("requestId", UUID.randomUUID().toString());
                status.put("runEpoch", epoch);
                status.put("localSessionId", local);
                status.put("targetRequestId", create.getString("requestId"));
                JSONObject statusResult = reply(client.call(4, status.toString().getBytes(StandardCharsets.UTF_8), 15000));
                require(statusResult.getBoolean("ok") && statusResult.getJSONObject("data").getString("state").equals("known"), "status rejected " + statusResult);
                result.putString("stream", "OPENCODE_STORE_PROBE_OK");
            } catch (Throwable error) {
                failure.set(error);
                result.putString("stream", "OPENCODE_STORE_PROBE_FAILED: " + error);
            } finally {
                if (client != null) client.close();
            }
        }, "OpenCodeStoreProbe");
        worker.start();
        try { worker.join(60000L); } catch (InterruptedException error) { failure.set(error); }
        Throwable error = failure.get();
        if (error != null) {
            result.putString("stream", "OPENCODE_STORE_PROBE_FAILED: " + error);
            finish(1, result);
        } else finish(0, result);
    }

    private static final class StoreCallback extends IOpenCodeImageStore.Stub {
        final OpenCodeBinderClient client;
        final String bindingHash;
        final String handshakeId;
        final String closureHash;
        final String migrationsHash;
        final String epoch;
        final String challenge;
        Map<String, Object> dbBinding;
        JSONObject ticket;
        String committedGeneration;
        String committedHash;
        String committedUpstream;
        byte[] committedImage;

        StoreCallback(OpenCodeBinderClient client, String bindingHash, String handshakeId,
                String closureHash, String migrationsHash, String epoch) {
            this.client = client;
            this.bindingHash = bindingHash;
            this.handshakeId = handshakeId;
            this.closureHash = closureHash;
            this.migrationsHash = migrationsHash;
            this.epoch = epoch;
            byte[] bytes = new byte[32];
            new SecureRandom().nextBytes(bytes);
            StringBuilder hex = new StringBuilder();
            for (byte b : bytes) hex.append(String.format("%02x", b & 255));
            this.challenge = hex.toString();
        }

        @Override public byte[] confirm(byte[] request) {
            try {
                JSONObject value = new JSONObject(new String(request, StandardCharsets.UTF_8));
                require(value.getString("op").equals("confirm"), "confirm op");
                JSONObject params = value.getJSONObject("params");
                require(params.getString("handshakeId").equals(handshakeId), "confirm handshake");
                JSONObject data = new JSONObject();
                data.put("challenge", params.getString("challenge"));
                data.put("accepted", true);
                return storeReply("confirm", value.getString("requestId"), value.getString("runEpoch"), bindingHash, data);
            } catch (Exception error) { throw new IllegalStateException(error); }
        }

        @Override public OpenCodeCheckoutReply checkout(byte[] request) {
            try {
                JSONObject value = new JSONObject(new String(request, StandardCharsets.UTF_8));
                require(value.getString("op").equals("checkout"), "checkout op");
                JSONObject params = value.getJSONObject("params");
                String requestId = value.getString("requestId");
                ticket = new JSONObject();
                ticket.put("leaseId", UUID.randomUUID().toString());
                ticket.put("requestHash", params.getString("requestHash"));
                JSONObject data = new JSONObject();
                data.put("ticket", ticket);
                if (committedHash == null) {
                    data.put("generation", "0");
                    data.put("sha256", JSONObject.NULL);
                    data.put("bytes", 0);
                    data.put("upstreamSessionId", JSONObject.NULL);
                } else {
                    data.put("generation", committedGeneration);
                    data.put("sha256", committedHash);
                    data.put("bytes", committedImage.length);
                    data.put("upstreamSessionId", JSONObject.NULL);
                }
                data.put("migrationsHash", migrationsHash);
                String workerHash = params.getString("requestHash");
                if ("readSession".equals(params.getString("task")) && committedUpstream != null) {
                    JSONObject workerParams = new JSONObject();
                    workerParams.put("dbBinding", new JSONObject(dbBinding));
                    workerParams.put("upstreamSessionId", committedUpstream);
                    workerParams.put("limit", params.get("limit"));
                    workerHash = hash("readSession", bindingHash, workerParams);
                }
                data.put("workerRequestHash", workerHash);
                OpenCodeCheckoutReply reply = new OpenCodeCheckoutReply();
                reply.envelope = storeReply("checkout", requestId, value.getString("runEpoch"), bindingHash, data);
                reply.image = committedHash == null ? null : pipe(committedImage);
                return reply;
            } catch (Exception error) { throw new IllegalStateException(error); }
        }

        @Override public byte[] publish(byte[] request, ParcelFileDescriptor candidate) {
            try {
                JSONObject value = new JSONObject(new String(request, StandardCharsets.UTF_8));
                require(value.getString("op").equals("publish"), "publish op");
                JSONObject params = value.getJSONObject("params");
                require(params.getJSONObject("ticket").toString().equals(ticket.toString()), "publish ticket");
                byte[] image = read(candidate);
                String hash = OfflineWorkerSession.digest(image);
                require(params.getInt("candidateBytes") == image.length, "candidate bytes");
                String generation = params.getString("baseGeneration").equals("0") ? "1"
                        : Long.toString(Long.parseLong(params.getString("baseGeneration")) + 1);
                JSONObject verifyParams = new JSONObject();
                verifyParams.put("ticket", params.getJSONObject("ticket"));
                verifyParams.put("phase", "candidate");
                verifyParams.put("verifyId", UUID.randomUUID().toString());
                verifyParams.put("generation", generation);
                verifyParams.put("imageHash", hash);
                verifyParams.put("migrationsHash", migrationsHash);
                verifyParams.put("createReceipt", params.get("createReceipt"));
                verifyParams.put("bytes", image.length);
                JSONObject verify = storeRequest("verifyImage", value.getString("requestId"), epoch, bindingHash, verifyParams);
                JSONObject verified = new JSONObject(new String(client.verifyImage(verify.toString().getBytes(StandardCharsets.UTF_8), pipe(image), 15000), StandardCharsets.UTF_8));
                require(verified.getBoolean("ok"), "candidate verify rejected " + verified);
                verifyParams.put("phase", "committed");
                verifyParams.put("verifyId", UUID.randomUUID().toString());
                JSONObject committedVerify = storeRequest("verifyImage", value.getString("requestId"), epoch, bindingHash, verifyParams);
                JSONObject committed = new JSONObject(new String(client.verifyImage(committedVerify.toString().getBytes(StandardCharsets.UTF_8), pipe(image), 15000), StandardCharsets.UTF_8));
                require(committed.getBoolean("ok"), "committed verify rejected " + committed);
                committedGeneration = generation;
                committedHash = hash;
                committedImage = image;
                if (!params.isNull("createReceipt")) {
                    committedUpstream = params.getJSONObject("createReceipt").getString("upstreamSessionId");
                }
                JSONObject data = new JSONObject();
                data.put("ticket", params.getJSONObject("ticket"));
                data.put("generation", generation);
                data.put("imageHash", hash);
                data.put("createReceipt", params.get("createReceipt"));
                return storeReply("publish", value.getString("requestId"), value.getString("runEpoch"), bindingHash, data);
            } catch (Exception error) { throw new IllegalStateException(error); }
        }

        @Override public byte[] release(byte[] request) {
            try {
                JSONObject value = new JSONObject(new String(request, StandardCharsets.UTF_8));
                require(value.getString("op").equals("release"), "release op");
                JSONObject data = new JSONObject();
                data.put("ticket", value.getJSONObject("params").getJSONObject("ticket"));
                data.put("released", true);
                JSONObject observation = value.getJSONObject("params").optJSONObject("observation");
                data.put("state", observation != null ? observation.getString("status") : JSONObject.NULL);
                return storeReply("release", value.getString("requestId"), value.getString("runEpoch"), bindingHash, data);
            } catch (Exception error) { throw new IllegalStateException(error); }
        }
    }

    private static Map<String, Object> dbBinding(JSONObject binding, String principal, String project, String store) throws Exception {
        Map<String, Object> value = new LinkedHashMap<>();
        value.put("localPrincipalId", principal);
        value.put("projectId", project);
        value.put("serviceStoreId", store);
        value.put("componentId", binding.getString("componentId"));
        value.put("generation", binding.getString("generation"));
        value.put("runtimeBuild", binding.getString("runtimeBuild"));
        return value;
    }

    private static String hash(String op, String bindingHash, JSONObject params) throws Exception {
        Map<String, Object> value = new LinkedHashMap<>();
        value.put("op", op);
        value.put("bindingHash", bindingHash);
        // JSONObject 只用于测试端组装；先转为基础集合，避免把 Android JSON 包装类型传入规范化器。
        value.put("params", OfflineWorkerSession.readObject(params.toString().getBytes(StandardCharsets.UTF_8)));
        return OfflineWorkerSession.digest(OfflineWorkerSession.canonical(value).getBytes(StandardCharsets.UTF_8));
    }

    private static JSONObject storeRequest(String op, String requestId, String epoch, String bindingHash, Object... pairs) throws Exception {
        JSONObject params = pairs.length == 1 && pairs[0] instanceof JSONObject ? (JSONObject) pairs[0] : new JSONObject();
        if (!(pairs.length == 1 && pairs[0] instanceof JSONObject)) {
            for (int i = 0; i < pairs.length; i += 2) params.put((String) pairs[i], pairs[i + 1]);
        }
        return storeRequest(op, requestId, epoch, bindingHash, params);
    }

    private static JSONObject storeRequest(String op, String requestId, String epoch, String bindingHash, JSONObject params) throws Exception {
        JSONObject value = new JSONObject();
        value.put("protocol", STORE);
        value.put("op", op);
        value.put("requestId", requestId);
        value.put("runEpoch", epoch);
        value.put("bindingHash", bindingHash);
        value.put("params", params);
        return value;
    }

    private static byte[] storeReply(String op, String requestId, String epoch, String bindingHash, JSONObject data) throws Exception {
        JSONObject value = new JSONObject();
        value.put("protocol", STORE);
        value.put("op", op);
        value.put("requestId", requestId);
        value.put("runEpoch", epoch);
        value.put("bindingHash", bindingHash);
        value.put("ok", true);
        value.put("data", data);
        return value.toString().getBytes(StandardCharsets.UTF_8);
    }

    private static JSONObject reply(OpenCodeReadReply reply) throws Exception { return new JSONObject(new String(reply.envelope, StandardCharsets.UTF_8)); }
    private static byte[] read(ParcelFileDescriptor fd) throws IOException {
        try (InputStream input = new ParcelFileDescriptor.AutoCloseInputStream(fd)) {
            ByteArrayOutputStream output = new ByteArrayOutputStream();
            byte[] buffer = new byte[8192];
            for (int count; (count = input.read(buffer)) > 0; ) output.write(buffer, 0, count);
            return output.toByteArray();
        }
    }
    private static ParcelFileDescriptor pipe(byte[] bytes) throws IOException {
        ParcelFileDescriptor[] pipe = ParcelFileDescriptor.createPipe();
        Thread thread = new Thread(() -> {
            try (var output = new ParcelFileDescriptor.AutoCloseOutputStream(pipe[1])) { output.write(bytes); }
            catch (IOException ignored) { }
        }, "OpenCodeStoreTestPipe");
        thread.setDaemon(true);
        thread.start();
        return pipe[0];
    }
    private static JSONObject json(android.content.Context context, String name) throws Exception {
        ByteArrayOutputStream output = new ByteArrayOutputStream();
        try (InputStream input = context.getAssets().open(name)) {
            byte[] buffer = new byte[4096];
            for (int count; (count = input.read(buffer)) > 0; ) output.write(buffer, 0, count);
        }
        return new JSONObject(new String(output.toByteArray(), StandardCharsets.UTF_8));
    }
    private static void require(boolean condition, String message) { if (!condition) throw new IllegalStateException(message); }
}