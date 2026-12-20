package com.aimeta.gamegen;

import android.app.Instrumentation;
import android.content.Context;
import android.os.Bundle;
import android.os.Looper;

import com.aimeta.gamegen.opencode.ipc.v1.OpenCodeReadReply;

import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.UUID;
import java.util.concurrent.atomic.AtomicReference;

/** 标准 Instrumentation 设备探针：目标应用进程内调用真实 Binder。 */
public final class OfflineSessionProbeInstrumentation extends Instrumentation {
    @Override public void onCreate(Bundle arguments) {
        super.onCreate(arguments);
        start();
    }

    @Override public void onStart() {
        Bundle result = new Bundle();
        AtomicReference<Throwable> failure = new AtomicReference<>();
        Thread worker = new Thread(() -> {
            OpenCodeBinderClient client = null;
            try {
                if (Looper.myLooper() == Looper.getMainLooper()) throw new IllegalStateException("probe on main");
                Context context = getTargetContext();
                JSONObject installation = json(context, "opencode/installation.json");
                JSONObject installed = installation.getJSONObject("installed");
                JSONObject binding = installed.getJSONObject("binding");
                JSONObject request = new JSONObject();
                request.put("protocol", "gg-android-opencode-offline-session/1");
                request.put("requestId", UUID.randomUUID().toString());
                byte[] nonce = new byte[32];
                new SecureRandom().nextBytes(nonce);
                StringBuilder hex = new StringBuilder();
                for (byte b : nonce) hex.append(String.format("%02x", b & 255));
                request.put("nonce", hex.toString());
                request.put("localPrincipalId", "01a1d8ab-37ad-4652-a9b5-5ab0d0ef7a7f");
                request.put("projectId", "01a1d8ab-37ad-4652-a9b5-5ab0d0ef7a80");
                request.put("serviceStoreId", "01a1d8ab-37ad-4652-a9b5-5ab0d0ef7a81");
                request.put("expected", binding);
                client = OpenCodeBinderClient.connect(context, "com.aimeta.gamegen",
                        "com.aimeta.gamegen.opencode.OfflineSessionService", installed.getString("signerSha256"),
                        installation.getString("runtimeFilename"), installed.getString("runtimeArtifactSha256"), 15000);
                OpenCodeReadReply handshakeReply = client.call(0, request.toString().getBytes(StandardCharsets.UTF_8), 2000);
                JSONObject handshake = new JSONObject(new String(handshakeReply.envelope, StandardCharsets.UTF_8));
                result.putString("handshake", handshake.toString());
                if (!handshake.getBoolean("ok")) throw new IllegalStateException("handshake rejected: " + handshake);
                String epoch = handshake.getString("runEpoch");
                JSONObject health = new JSONObject();
                health.put("protocol", "gg-android-opencode-offline-session/1");
                health.put("requestId", UUID.randomUUID().toString());
                health.put("runEpoch", epoch);
                OpenCodeReadReply healthReply = client.call(1, health.toString().getBytes(StandardCharsets.UTF_8), 2000);
                JSONObject healthResult = new JSONObject(new String(healthReply.envelope, StandardCharsets.UTF_8));
                result.putString("health", healthResult.toString());
                if (!healthResult.getBoolean("ok")) throw new IllegalStateException("health rejected");
                result.putString("stream", "OPENCODE_INSTRUMENTATION_OK");
            } catch (Throwable error) {
                failure.set(error);
                result.putString("stream", "OPENCODE_INSTRUMENTATION_FAILED: " + error);
            } finally {
                if (client != null) client.close();
            }
        }, "OpenCodeInstrumentation");
        worker.start();
        try {
            worker.join(30000L);
        } catch (InterruptedException error) {
            failure.set(error);
        }
        Throwable error = failure.get();
        if (error != null) {
            result.putString("error", error.toString());
            result.putString("stream", "OPENCODE_INSTRUMENTATION_FAILED: " + error);
            finish(1, result);
        } else {
            finish(0, result);
        }
    }

    private static JSONObject json(Context context, String name) throws Exception {
        ByteArrayOutputStream output = new ByteArrayOutputStream();
        try (InputStream input = context.getAssets().open(name)) {
            byte[] buffer = new byte[4096];
            for (int count; (count = input.read(buffer)) > 0; ) output.write(buffer, 0, count);
        }
        return new JSONObject(new String(output.toByteArray(), StandardCharsets.UTF_8));
    }
}
